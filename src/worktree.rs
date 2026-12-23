use std::{
    collections::HashSet,
    fs::{self, Metadata, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
};

use crate::{config::Config, specs::numbered_id};

const EXCLUDE_ENTRIES: [&str; 5] = [
    ".hypercoop/worktrees/",
    ".hypercoop/tasks/",
    ".hypercoop/artifacts/",
    ".hypercoop/decisions/",
    ".hypercoop/usage/",
];

pub const PRE_COMMIT_HOOK_CONTENT: &str = "#!/bin/sh\nexec hypercoop validate\n";
pub const INTEGRATION_LOCK_PATH: &str = ".hypercoop/integration.lock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub branch: String,
    pub path: String,
    pub base_commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeResult {
    Merged(String),
    Conflict(String),
}

pub fn is_git_repo(root: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(root.join(".git")) {
        Ok(entry) => Ok(entry.is_dir() || entry.is_file()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!(
            "failed to inspect .git in {}: {err}",
            root.display()
        )),
    }
}

pub fn has_head_commit(root: &Path) -> Result<bool, String> {
    if !is_git_repo(root)? {
        return Ok(false);
    }
    let output = run_git_raw(root, &["rev-parse", "--verify", "HEAD"])?;
    Ok(output.status.success())
}

pub fn ensure_git_exclude(root: &Path) -> Result<(), String> {
    if !is_git_repo(root)? {
        return Ok(());
    }
    let git_dir = resolve_git_common_dir(root)?;
    let exclude_path = git_dir.join("info").join("exclude");
    if let Some(parent) = exclude_path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    let existing = match fs::read_to_string(&exclude_path) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("{}: {err}", exclude_path.display())),
    };

    let mut missing = Vec::new();
    for entry in EXCLUDE_ENTRIES {
        if !existing.lines().any(|line| line.trim() == entry) {
            missing.push(entry);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    for entry in missing {
        updated.push_str(entry);
        updated.push('\n');
    }

    let parent = exclude_path.parent().expect("exclude path has parent");
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|err| format!("{}: {err}", exclude_path.display()))?;
    temp.write_all(updated.as_bytes())
        .map_err(|err| format!("{}: {err}", exclude_path.display()))?;
    temp.persist(&exclude_path)
        .map_err(|err| format!("{}: {}", exclude_path.display(), err.error))?;
    Ok(())
}

pub fn create(root: &Path, config: &Config, task_id: &str) -> Result<WorktreeInfo, String> {
    if !numbered_id(task_id, "T") {
        return Err(format!("invalid task ID '{task_id}'"));
    }
    if !has_head_commit(root)? {
        return Err("git repository has no HEAD commit".into());
    }

    let branch = format!("hc/{}", task_id.to_ascii_lowercase());
    let base_dir = normalize_relative_dir(&config.worktree_dir);
    let wt_rel = format!("{base_dir}/{task_id}");

    ensure_git_exclude(root)?;

    let abs_worktree = resolve_worktree_path(root, &wt_rel);
    if let Some(parent) = abs_worktree.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }

    let base_commit = run_git_checked(root, &["rev-parse", "HEAD"])?;
    let abs_str = abs_worktree
        .to_str()
        .ok_or_else(|| "worktree path is not valid UTF-8".to_owned())?;
    run_git_checked(root, &["worktree", "add", "-b", &branch, abs_str, "HEAD"])?;

    Ok(WorktreeInfo {
        branch,
        path: wt_rel,
        base_commit,
    })
}

pub struct IntegrationLock {
    path: PathBuf,
}

impl IntegrationLock {
    pub fn acquire(root: &Path) -> Result<Self, String> {
        let state_dir = ensure_real_dir(root, ".hypercoop")?;
        let path = state_dir.join("integration.lock");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "pid={}", std::process::id());
                Ok(Self { path })
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(format!(
                "integration gate is currently locked by another concurrent merge ({})",
                INTEGRATION_LOCK_PATH
            )),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }
}

impl Drop for IntegrationLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct GateWorktreeGuard {
    root: PathBuf,
    gate_abs: PathBuf,
}

impl Drop for GateWorktreeGuard {
    fn drop(&mut self) {
        if let Some(abs_str) = self.gate_abs.to_str() {
            let _ = run_git_raw(&self.root, &["worktree", "remove", "--force", abs_str]);
        }
        let _ = run_git_raw(&self.root, &["worktree", "prune"]);
        if fs::symlink_metadata(&self.gate_abs).is_ok() {
            let _ = fs::remove_dir_all(&self.gate_abs);
            let _ = run_git_raw(&self.root, &["worktree", "prune"]);
        }
    }
}

pub fn is_clean(worktree_path: &Path) -> Result<bool, String> {
    let output = run_git_checked(
        worktree_path,
        &["status", "--porcelain", "--untracked-files=normal"],
    )?;
    Ok(output.trim().is_empty())
}

pub fn diff_from_base(worktree_path: &Path, base_commit: &str) -> Result<(String, String), String> {
    let base = base_commit.trim();
    if base.is_empty()
        || base.starts_with('-')
        || base.chars().any(char::is_whitespace)
        || base.contains('\0')
    {
        return Err(format!("invalid base commit '{base_commit}'"));
    }
    let range = format!("{base}..HEAD");
    let stat_out = run_git_raw(worktree_path, &["diff", "--stat", &range])?;
    if !stat_out.status.success() {
        return Err(format!(
            "git diff --stat {range} failed: {}",
            combine_output(&stat_out)
        ));
    }
    let diff_out = run_git_raw(worktree_path, &["diff", &range])?;
    if !diff_out.status.success() {
        return Err(format!(
            "git diff {range} failed: {}",
            combine_output(&diff_out)
        ));
    }
    let stat = String::from_utf8_lossy(&stat_out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    let diff = String::from_utf8_lossy(&diff_out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    Ok((stat, diff))
}

pub fn merge_and_cleanup(
    root: &Path,
    branch: &str,
    worktree_rel: &str,
    task_id: &str,
    description: &str,
) -> Result<MergeResult, String> {
    merge_task_branch_gated(
        root,
        ".hypercoop/worktrees",
        branch,
        worktree_rel,
        task_id,
        description,
        None,
    )
}

pub fn merge_task_branch_gated(
    root: &Path,
    worktree_dir: &str,
    branch: &str,
    worktree_rel: &str,
    task_id: &str,
    description: &str,
    test_cmd: Option<&str>,
) -> Result<MergeResult, String> {
    if let Some(cmd) = test_cmd
        && cmd.trim().is_empty()
    {
        return Err("integration test command must not be empty".into());
    }

    let _lock = IntegrationLock::acquire(root)?;
    merge_task_branch_gated_locked(
        root,
        worktree_dir,
        branch,
        worktree_rel,
        task_id,
        description,
        test_cmd,
        &_lock,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn merge_task_branch_gated_locked(
    root: &Path,
    worktree_dir: &str,
    branch: &str,
    worktree_rel: &str,
    task_id: &str,
    _description: &str,
    test_cmd: Option<&str>,
    _lock: &IntegrationLock,
) -> Result<MergeResult, String> {
    if let Some(cmd) = test_cmd
        && cmd.trim().is_empty()
    {
        return Err("integration test command must not be empty".into());
    }

    let abs_worktree = resolve_worktree_path(root, worktree_rel);
    if !abs_worktree.is_dir() {
        return Err(format!(
            "task worktree does not exist at {}",
            abs_worktree.display()
        ));
    }
    if !is_clean(&abs_worktree)? {
        return Err("worktree has uncommitted changes; commit them before completing".into());
    }
    if merge_in_progress(root)? {
        return Err("main repository has a merge in progress".into());
    }
    let main_head = run_git_checked(root, &["rev-parse", "HEAD"])?;
    let branch_head = run_git_checked(root, &["rev-parse", branch])?;
    // The review saw the worktree's HEAD; merging only the branch would drop the difference.
    if run_git_checked(&abs_worktree, &["rev-parse", "HEAD"])? != branch_head {
        return Err(format!(
            "the task worktree is not on the tip of {branch}; put its commits on that branch and check it out before completing"
        ));
    }
    ensure_main_safe_to_merge(root, &main_head, &branch_head)?;

    let merge_tree_out = run_git_raw(
        root,
        &[
            "-c",
            "merge.renames=false",
            "merge-tree",
            "--write-tree",
            "--name-only",
            "-z",
            "--no-messages",
            &main_head,
            &branch_head,
        ],
    )?;

    let exit_code = merge_tree_out.status.code();
    let tree_sha = match exit_code {
        Some(0) => parse_merge_tree_sha(&merge_tree_out.stdout)?,
        Some(1) => {
            let conflicted = parse_merge_tree_conflicts(&merge_tree_out.stdout);
            let details = if conflicted.is_empty() {
                combine_output(&merge_tree_out)
            } else {
                format!("conflicted files: {}", conflicted.join(", "))
            };
            return Ok(MergeResult::Conflict(details));
        }
        _ => {
            return Err(format!(
                "git merge-tree failed: {}",
                combine_output(&merge_tree_out)
            ));
        }
    };

    if let Some(cmd) = test_cmd.map(str::trim).filter(|s| !s.is_empty()) {
        let gate_commit = commit_tree_with_fallback(
            root,
            &tree_sha,
            &main_head,
            &branch_head,
            "Test integrated changes",
        )?;

        let base_dir = normalize_relative_dir(worktree_dir);
        let gate_rel = format!("{base_dir}/_gate_{task_id}");
        let gate_abs = resolve_worktree_path(root, &gate_rel);
        if fs::symlink_metadata(&gate_abs).is_ok() {
            if let Some(abs_str) = gate_abs.to_str() {
                let _ = run_git_raw(root, &["worktree", "remove", "--force", abs_str]);
            }
            let _ = run_git_raw(root, &["worktree", "prune"]);
        }
        if let Some(parent) = gate_abs.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
        }
        let gate_abs_str = gate_abs
            .to_str()
            .ok_or_else(|| "gate worktree path is not valid UTF-8".to_owned())?;
        run_git_checked(
            root,
            &["worktree", "add", "--detach", gate_abs_str, &gate_commit],
        )?;
        let _gate_guard = GateWorktreeGuard {
            root: root.to_path_buf(),
            gate_abs: gate_abs.clone(),
        };

        let target_from_env = ["CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"]
            .iter()
            .any(|name| std::env::var_os(name).is_some());
        if !target_from_env {
            reuse_build_folder(&abs_worktree, &gate_abs, cargo_home().as_deref());
        }

        let test_output = run_shell_command(&gate_abs, cmd)?;
        if !test_output.status.success() {
            let code = test_output
                .status
                .code()
                .map_or_else(|| "signal".to_owned(), |c| c.to_string());
            return Err(format!(
                "integration gate failed for {task_id} (`{cmd}` exited with {code}): {}",
                combine_output(&test_output)
            ));
        }
    }

    let current_head = run_git_checked(root, &["rev-parse", "HEAD"])?;
    if current_head != main_head {
        return Err(format!(
            "main repository HEAD changed during integration gate (expected {main_head}, found {current_head})"
        ));
    }

    // Merge only the commit that was tested; a moved branch keeps its newer work and worktree.
    let current_branch = run_git_checked(root, &["rev-parse", branch])?;
    if current_branch != branch_head {
        return Err(format!(
            "task branch {branch} moved during integration gate (expected {branch_head}, found {current_branch}); re-run QA on the new commit"
        ));
    }

    let merge_output = run_git_with_identity_fallback(
        root,
        &[
            "merge",
            "--no-ff",
            "--no-log",
            &branch_head,
            "-m",
            "Merge changes",
        ],
    )?;
    if !merge_output.status.success() {
        let msg = if merge_in_progress(root)? {
            let details = merge_conflict_details(root, &merge_output);
            run_git_checked(root, &["merge", "--abort"])?;
            details
        } else {
            combine_output(&merge_output)
        };
        return Err(format!("git merge failed: {msg}"));
    }

    let commit_sha = run_git_checked(root, &["rev-parse", "HEAD"])?;
    let abs_str = abs_worktree
        .to_str()
        .ok_or_else(|| "worktree path is not valid UTF-8".to_owned())?;
    run_git_checked(root, &["worktree", "remove", abs_str])?;
    run_git_checked(root, &["branch", "-d", branch])?;

    Ok(MergeResult::Merged(commit_sha))
}

/// Moves the task's Cargo `target` into the checkout under test, so that external dependencies
/// are not compiled again. That checkout is newer than everything in the folder, so Cargo builds
/// the merged code. The task's finished programs are deleted first: a test command that runs one
/// without building it must not find the code from before the merge. The folder is never moved
/// back: Cargo could then run merged code in the task worktree. A deletion or a move that fails
/// only costs a full build.
fn reuse_build_folder(task: &Path, gate: &Path, cargo_home: Option<&Path>) {
    let from = task.join("target");
    let to = gate.join("target");
    if !gate.join("Cargo.toml").is_file()
        || !fs::symlink_metadata(&from).is_ok_and(|entry| entry.is_dir())
        || !from.join("CACHEDIR.TAG").is_file()
        || fs::symlink_metadata(&to).is_ok()
        || !run_git_raw(task, &["check-ignore", "-q", "target"]).is_ok_and(|o| o.status.success())
    {
        return;
    }
    let target_from_config = [task, gate]
        .iter()
        .flat_map(|dir| dir.ancestors())
        .map(|dir| dir.join(".cargo"))
        .chain(cargo_home.map(Path::to_path_buf))
        .any(|dir| {
            ["config", "config.toml"]
                .iter()
                .any(|name| sets_target_dir(&dir.join(name)))
        });
    if !target_from_config && keep_only_build_cache(&from, 0).is_ok() {
        let _ = fs::rename(from, to);
    }
}

/// Deletes everything from a Cargo `target` folder except what Cargo itself reads to skip work.
/// Profiles are `target/<profile>` or `target/<triple>/<profile>`. Newer versions of Cargo keep
/// everything they reuse in the profile's `build`, older ones also in `.fingerprint` and `deps`.
fn keep_only_build_cache(dir: &Path, depth: usize) -> io::Result<()> {
    let is_profile = depth > 0
        && [".fingerprint", "build"]
            .iter()
            .any(|name| dir.join(name).is_dir());
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let (path, name) = (entry.path(), entry.file_name());
        let is_dir = entry.file_type()?.is_dir();
        if is_profile && is_dir && name == "deps" {
            // Test programs and binaries; external dependencies only leave libraries here.
            for file in fs::read_dir(&path)? {
                let file = file?.path();
                if file.extension().is_none_or(|ext| ext == "exe") && !file.is_dir() {
                    fs::remove_file(file)?;
                }
            }
        } else if is_profile && is_dir {
            if ![".fingerprint", "build", "incremental"].contains(&&*name.to_string_lossy()) {
                fs::remove_dir_all(path)?;
            }
        } else if is_dir && depth < 2 {
            keep_only_build_cache(&path, depth + 1)?;
        } else if is_dir {
            fs::remove_dir_all(path)?;
        } else if depth > 0 || (name != "CACHEDIR.TAG" && name != ".rustc_info.json") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            std::env::var_os(home).map(|home| PathBuf::from(home).join(".cargo"))
        })
}

/// Whether this Cargo configuration file sets `build.target-dir`; a file that cannot be read
/// might, so it counts.
fn sets_target_dir(config: &Path) -> bool {
    match fs::read_to_string(config) {
        Ok(text) => toml::from_str::<toml::Table>(&text).map_or(true, |table| {
            table
                .get("build")
                .is_some_and(|build| build.get("target-dir").is_some())
        }),
        Err(err) => err.kind() != io::ErrorKind::NotFound,
    }
}

pub fn remove(
    root: &Path,
    branch: Option<&str>,
    worktree_rel: Option<&str>,
    force: bool,
) -> Result<(), String> {
    if !is_git_repo(root)? {
        return Ok(());
    }

    let refuse_unmerged = |cwd: &Path, commit: &str, what: &str| {
        if force || is_ancestor(cwd, commit, &run_git_checked(root, &["rev-parse", "HEAD"])?)? {
            return Ok(());
        }
        Err(format!(
            "{what} has commits that are not merged; they were kept (--force discards them)"
        ))
    };

    // Check everything before removing anything, so a refusal leaves the task as it was.
    let branch = match branch {
        Some(name) => {
            let ref_name = format!("refs/heads/{name}");
            let exists = run_git_raw(root, &["show-ref", "--verify", "--quiet", &ref_name])?;
            if exists.status.success() {
                refuse_unmerged(root, &ref_name, &format!("branch {name}"))?;
                Some(name)
            } else {
                None
            }
        }
        None => None,
    };

    if let Some(rel) = worktree_rel {
        let abs_worktree = resolve_worktree_path(root, rel);
        if fs::symlink_metadata(&abs_worktree).is_ok() {
            let abs_str = abs_worktree
                .to_str()
                .ok_or_else(|| "worktree path is not valid UTF-8".to_owned())?;
            if force {
                run_git_checked(root, &["worktree", "remove", "--force", abs_str])?;
            } else {
                // A detached HEAD can hold commits that no branch points to.
                refuse_unmerged(&abs_worktree, "HEAD", "the task worktree")?;
                run_git_checked(
                    root,
                    &[
                        "-c",
                        "status.showUntrackedFiles=normal",
                        "worktree",
                        "remove",
                        abs_str,
                    ],
                )?;
            }
        }
        run_git_checked(root, &["worktree", "prune"])?;
    }

    if let Some(branch_name) = branch {
        // Again, in case a live worker committed meanwhile. `-d` would compare with an upstream.
        refuse_unmerged(
            root,
            &format!("refs/heads/{branch_name}"),
            &format!("branch {branch_name}"),
        )?;
        run_git_checked(root, &["branch", "-D", branch_name])?;
    }

    Ok(())
}

fn is_ancestor(cwd: &Path, commit: &str, of: &str) -> Result<bool, String> {
    let output = run_git_raw(cwd, &["merge-base", "--is-ancestor", commit, of])?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!(
            "git merge-base --is-ancestor failed: {}",
            combine_output(&output)
        )),
    }
}

/// Commit to review a task from. After a merge of main into the worktree, the claim-time base would
/// put main's own changes in the diff, so use the newest main commit that the worktree merged.
pub fn review_base(root: &Path, worktree_path: &Path, base_commit: &str) -> Result<String, String> {
    let main_head = run_git_checked(root, &["rev-parse", "HEAD"])?;
    let task_head = run_git_checked(worktree_path, &["rev-parse", "HEAD"])?;
    let output = run_git_raw(worktree_path, &["merge-base", &main_head, &task_head])?;
    let merge_base = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    // On the task's own line, the merge base may be a task commit that someone merged by hand.
    // Starting there would hide it from the review, so keep the claim-time base.
    let range = format!("{base_commit}..{task_head}");
    let own_line = run_git_checked(worktree_path, &["rev-list", "--first-parent", &range])?;
    if output.status.success()
        && !own_line.lines().any(|commit| commit == merge_base)
        && is_ancestor(worktree_path, base_commit, &merge_base)?
    {
        return Ok(merge_base);
    }
    Ok(base_commit.to_owned())
}

fn normalize_relative_dir(dir: &str) -> String {
    let replaced = dir.trim().replace('\\', "/");
    let mut trimmed = replaced.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed.trim_end_matches('/').to_owned()
}

pub(crate) fn resolve_worktree_path(root: &Path, rel: &str) -> PathBuf {
    let base = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    // Windows canonicalize returns \\?\ verbatim paths, which `git worktree add` rejects.
    #[cfg(windows)]
    let base = match base.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(plain) if !plain.starts_with("UNC\\") => PathBuf::from(plain),
        _ => base,
    };
    base.join(rel)
}

fn ensure_real_dir(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut current = root.to_path_buf();
    for component in Path::new(rel).components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    let dir = root.join(rel);
    fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    Ok(dir)
}

fn is_link(entry: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    entry.file_type().is_symlink()
}

fn ensure_main_safe_to_merge(root: &Path, main_head: &str, branch: &str) -> Result<(), String> {
    let status_out = run_git_raw(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=no"],
    )?;
    if !status_out.status.success() {
        return Err(format!(
            "git status failed: {}",
            combine_output(&status_out)
        ));
    }
    if status_out.stdout.is_empty() {
        return Ok(());
    }

    let merge_base = run_git_checked(root, &["merge-base", main_head, branch])
        .map_err(|_| "main repository has uncommitted changes to tracked files".to_owned())?;
    let range = format!("{merge_base}..{branch}");
    let branch_diff_out =
        run_git_raw(root, &["diff", "--name-only", "--no-renames", "-z", &range])?;
    if !branch_diff_out.status.success() {
        return Err(format!(
            "git diff --name-only {range} failed: {}",
            combine_output(&branch_diff_out)
        ));
    }
    let branch_changed: HashSet<String> = branch_diff_out
        .stdout
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .collect();

    let mut entries = status_out.stdout.split(|&b| b == 0);
    while let Some(raw_entry) = entries.next() {
        if raw_entry.is_empty() {
            continue;
        }
        let entry = std::str::from_utf8(raw_entry)
            .map_err(|_| "git status returned non-UTF-8 path".to_owned())?;
        if entry.len() < 4 || entry.as_bytes()[2] != b' ' {
            return Err("main repository has uncommitted changes to tracked files".into());
        }
        let xy = &entry[..2];
        let path = &entry[3..];
        if xy.starts_with('R') || xy.starts_with('C') {
            let _ = entries.next();
            return Err(format!(
                "main repository has uncommitted changes to tracked files ({path})"
            ));
        }
        let workflow_file = matches!(
            path,
            "docs/TASKS.md"
                | "docs/LESSONS.md"
                | ".hypercoop/config.toml"
                | ".hypercoop/approval.toml"
        );
        // A corrected glossary may also drop or retype a page.
        let allowed_workflow_state = ((xy == " M" && workflow_file)
            || (matches!(xy, " M" | " D" | " T") && path.starts_with("docs/glossary/")))
            && !branch_changed.contains(path);
        if !allowed_workflow_state {
            return Err(format!(
                "main repository has uncommitted changes to tracked files ({path})"
            ));
        }
    }

    Ok(())
}

fn parse_merge_tree_sha(stdout: &[u8]) -> Result<String, String> {
    let first = stdout
        .split(|&b| b == 0)
        .next()
        .and_then(|slice| std::str::from_utf8(slice).ok())
        .map(str::trim)
        .unwrap_or_default();
    if first.len() >= 40 && first.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(first.to_owned())
    } else {
        Err(format!(
            "unexpected git merge-tree output: {}",
            String::from_utf8_lossy(stdout)
        ))
    }
}

fn parse_merge_tree_conflicts(stdout: &[u8]) -> Vec<String> {
    stdout
        .split(|&b| b == 0)
        .skip(1)
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .take_while(|entry| !entry.is_empty())
        .collect()
}

fn commit_tree_with_fallback(
    root: &Path,
    tree_sha: &str,
    main_head: &str,
    branch_head: &str,
    message: &str,
) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(root).args([
        "commit-tree",
        tree_sha,
        "-p",
        main_head,
        "-p",
        branch_head,
        "-m",
        message,
    ]);
    apply_identity_fallback(root, &mut cmd);
    let output = cmd
        .output()
        .map_err(|err| format!("failed to run git commit-tree: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "git commit-tree failed: {}",
            combine_output(&output)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn run_git_with_identity_fallback(cwd: &Path, args: &[&str]) -> Result<Output, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd).args(args);
    apply_identity_fallback(cwd, &mut cmd);
    cmd.output()
        .map_err(|err| format!("failed to run git {}: {err}", args.join(" ")))
}

fn apply_identity_fallback(root: &Path, cmd: &mut Command) {
    let has_name = std::env::var_os("GIT_AUTHOR_NAME").is_some()
        || run_git_raw(root, &["config", "--get", "user.name"]).is_ok_and(|o| {
            o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty()
        });
    let has_email = std::env::var_os("GIT_AUTHOR_EMAIL").is_some()
        || run_git_raw(root, &["config", "--get", "user.email"]).is_ok_and(|o| {
            o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty()
        });

    if !has_name {
        if std::env::var_os("GIT_AUTHOR_NAME").is_none() {
            cmd.env("GIT_AUTHOR_NAME", "Local Integration");
        }
        if std::env::var_os("GIT_COMMITTER_NAME").is_none() {
            cmd.env("GIT_COMMITTER_NAME", "Local Integration");
        }
    }
    if !has_email {
        if std::env::var_os("GIT_AUTHOR_EMAIL").is_none() {
            cmd.env("GIT_AUTHOR_EMAIL", "integration@localhost");
        }
        if std::env::var_os("GIT_COMMITTER_EMAIL").is_none() {
            cmd.env("GIT_COMMITTER_EMAIL", "integration@localhost");
        }
    }
}

/// Argument text for `cmd.exe` that runs `script` with its quotes intact: `/S` makes cmd
/// strip exactly the outer pair added here and leave the script's own quotes alone.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_cmd_line(script: &str) -> String {
    format!("/S /C \"{script}\"")
}

/// On Windows the gate command runs under `cmd.exe` (`&&` works, `sh` syntax does not). The
/// script goes through `raw_arg` because `Command::args` would re-quote it for the MSVC
/// argument rules, which `cmd.exe` does not follow.
fn run_shell_command(cwd: &Path, script: &str) -> Result<Output, String> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.raw_arg(windows_cmd_line(script));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    };
    cmd.current_dir(cwd)
        .output()
        .map_err(|err| format!("failed to run integration test command `{script}`: {err}"))
}

fn resolve_git_common_dir(root: &Path) -> Result<PathBuf, String> {
    let output = run_git_raw(root, &["rev-parse", "--git-common-dir"])?;
    if output.status.success() {
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !raw.is_empty() {
            let path = PathBuf::from(raw);
            return Ok(if path.is_relative() {
                root.join(path)
            } else {
                path
            });
        }
    }
    Ok(root.join(".git"))
}

fn merge_in_progress(root: &Path) -> Result<bool, String> {
    let output = run_git_raw(root, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])?;
    Ok(output.status.success())
}

fn merge_conflict_details(root: &Path, merge_output: &Output) -> String {
    let conflicted = run_git_raw(root, &["diff", "--name-only", "--diff-filter=U"])
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default();
    let msg = combine_output(merge_output);
    if conflicted.is_empty() {
        msg
    } else if msg.is_empty() {
        format!("conflicted files: {conflicted}")
    } else {
        format!(
            "{msg} (conflicted files: {})",
            conflicted.replace('\n', ", ")
        )
    }
}

fn run_git_raw(cwd: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .map_err(|err| format!("failed to run git {}: {err}", args.join(" ")))
}

fn run_git_checked(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = run_git_raw(cwd, args)?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            combine_output(&output)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn combine_output(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => "unknown git error".into(),
        (false, true) => stdout,
        (true, false) => stderr,
        (false, false) => format!("{stderr}; {stdout}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_folder_moves_only_when_every_condition_holds() {
        let dir = init_repo();
        let task = dir.path().join("task");
        let gate = dir.path().join("gate");
        let home = dir.path().join("cargo-home");
        let moved = |spoil: &dyn Fn()| {
            for path in [&task, &gate, &home] {
                let _ = fs::remove_dir_all(path);
                fs::create_dir_all(path).unwrap();
            }
            fs::write(dir.path().join(".gitignore"), "target\n").unwrap();
            fs::create_dir(task.join("target")).unwrap();
            fs::write(task.join("target/CACHEDIR.TAG"), "tag").unwrap();
            fs::write(gate.join("Cargo.toml"), "").unwrap();
            spoil();
            reuse_build_folder(&task, &gate, Some(&home));
            gate.join("target/CACHEDIR.TAG").is_file() && !task.join("target").exists()
        };
        let config = |base: &Path, name: &str, text: &str| {
            fs::create_dir_all(base.join(".cargo")).unwrap();
            fs::write(base.join(".cargo").join(name), text).unwrap();
        };
        assert!(moved(&|| {}));
        assert!(moved(&|| config(
            &gate,
            "config.toml",
            "[build]\njobs = 2\n"
        )));
        assert!(!moved(&|| fs::remove_file(gate.join("Cargo.toml")).unwrap()));
        assert!(!moved(&|| fs::remove_file(
            task.join("target/CACHEDIR.TAG")
        )
        .unwrap()));
        assert!(!moved(
            &|| fs::write(dir.path().join(".gitignore"), "").unwrap()
        ));
        assert!(!moved(&|| fs::create_dir(gate.join("target")).unwrap()));
        let other = "[build]\ntarget-dir = \"x\"\n";
        assert!(!moved(&|| config(&task, "config.toml", other)));
        assert!(!moved(&|| config(&gate, "config", other)));
        assert!(!moved(&|| config(&gate, "config", "not toml [")));
        assert!(!moved(
            &|| fs::write(home.join("config.toml"), other).unwrap()
        ));
        #[cfg(unix)]
        assert!(!moved(&|| {
            fs::rename(task.join("target"), task.join("real")).unwrap();
            std::os::unix::fs::symlink(task.join("real"), task.join("target")).unwrap();
        }));
    }

    #[test]
    fn windows_cmd_line_keeps_script_quotes() {
        assert_eq!(
            windows_cmd_line(r#"echo "a b" && cargo test"#),
            r#"/S /C "echo "a b" && cargo test""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn gate_command_with_quotes_runs_under_cmd() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_shell_command(dir.path(), r#""cmd" /C echo "a b" && echo done"#).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text}");
        assert!(text.contains("\"a b\"") && text.contains("done"), "{text}");
    }

    fn git(cwd: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            combine_output(&output)
        );
    }

    fn init_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init"]);
        git(dir.path(), &["config", "user.name", "Test User"]);
        git(dir.path(), &["config", "user.email", "test@example.com"]);
        fs::write(dir.path().join("README.md"), "initial\n").unwrap();
        git(dir.path(), &["add", "README.md"]);
        git(dir.path(), &["commit", "-m", "initial commit"]);
        dir
    }

    #[test]
    fn non_git_dir_and_unborn_head_checks() {
        let plain = tempfile::tempdir().unwrap();
        assert!(!is_git_repo(plain.path()).unwrap());
        assert!(!has_head_commit(plain.path()).unwrap());
        ensure_git_exclude(plain.path()).unwrap();

        let empty_repo = tempfile::tempdir().unwrap();
        git(empty_repo.path(), &["init"]);
        assert!(is_git_repo(empty_repo.path()).unwrap());
        assert!(!has_head_commit(empty_repo.path()).unwrap());
    }

    #[test]
    fn ensure_git_exclude_is_idempotent_and_ignores_gitignore() {
        let repo = init_repo();
        ensure_git_exclude(repo.path()).unwrap();
        ensure_git_exclude(repo.path()).unwrap();

        assert!(!repo.path().join(".gitignore").exists());
        let exclude = fs::read_to_string(repo.path().join(".git/info/exclude")).unwrap();
        for entry in EXCLUDE_ENTRIES {
            assert_eq!(
                exclude.lines().filter(|line| line.trim() == entry).count(),
                1,
                "missing or duplicate {entry} in exclude:\n{exclude}"
            );
        }
    }

    #[test]
    fn create_merge_and_cleanup_worktree() {
        let repo = init_repo();
        let config = Config::default();

        let info = create(repo.path(), &config, "T001").unwrap();
        assert_eq!(info.branch, "hc/t001");
        assert_eq!(info.path, ".hypercoop/worktrees/T001");
        let wt_dir = repo.path().join(&info.path);
        assert!(wt_dir.is_dir());
        assert!(is_clean(&wt_dir).unwrap());

        fs::write(wt_dir.join("feature.txt"), "done\n").unwrap();
        assert!(!is_clean(&wt_dir).unwrap());
        assert!(
            merge_and_cleanup(repo.path(), &info.branch, &info.path, "T001", "Add feature")
                .is_err()
        );

        git(&wt_dir, &["add", "feature.txt"]);
        git(&wt_dir, &["commit", "-m", "add feature"]);
        assert!(is_clean(&wt_dir).unwrap());

        let result =
            merge_and_cleanup(repo.path(), &info.branch, &info.path, "T001", "Add feature")
                .unwrap();
        let MergeResult::Merged(sha) = result else {
            panic!("expected Merged");
        };
        assert_eq!(sha.len(), 40);
        // git may check out CRLF on Windows (core.autocrlf)
        assert_eq!(
            fs::read_to_string(repo.path().join("feature.txt"))
                .unwrap()
                .replace("\r\n", "\n"),
            "done\n"
        );
        assert!(!wt_dir.exists());

        let branch_check = Command::new("git")
            .current_dir(repo.path())
            .args(["show-ref", "--verify", "--quiet", "refs/heads/hc/t001"])
            .status()
            .unwrap();
        assert!(!branch_check.success());
    }

    #[test]
    fn remove_keeps_unmerged_commits_and_untracked_files() {
        let repo = init_repo();
        let config = Config::default();
        let info = create(repo.path(), &config, "T001").unwrap();
        let wt = repo.path().join(&info.path);
        let release = |force| remove(repo.path(), Some(&info.branch), Some(&info.path), force);

        git(repo.path(), &["config", "status.showUntrackedFiles", "no"]);
        fs::write(wt.join("new.txt"), "wip\n").unwrap();
        assert!(release(false).is_err());
        assert!(wt.join("new.txt").exists());

        // The branch itself has nothing new: only the detached HEAD does.
        git(&wt, &["checkout", "--detach"]);
        git(&wt, &["add", "new.txt"]);
        git(&wt, &["commit", "-m", "detached work"]);
        let err = release(false).unwrap_err();
        assert!(err.contains("the task worktree"), "{err}");
        assert!(wt.join("new.txt").exists());
        let err = merge_and_cleanup(repo.path(), &info.branch, &info.path, "T001", "Detached")
            .unwrap_err();
        assert!(err.contains("not on the tip"), "{err}");
        assert!(wt.join("new.txt").exists());

        // Merged into main, but not into the branch's upstream: nothing is lost, so it goes.
        git(&wt, &["checkout", "-B", &info.branch]);
        git(repo.path(), &["branch", "old", "HEAD"]);
        git(repo.path(), &["merge", &info.branch]);
        git(&wt, &["branch", "--set-upstream-to=old"]);
        release(false).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn review_base_never_hides_task_commits() {
        let repo = init_repo();
        let config = Config::default();
        git(repo.path(), &["branch", "rewound"]);
        git(repo.path(), &["commit", "--allow-empty", "-m", "second"]);
        let info = create(repo.path(), &config, "T001").unwrap();
        let wt = repo.path().join(&info.path);
        let commit = |cwd: &Path, name: &str| {
            fs::write(cwd.join(name), "x\n").unwrap();
            git(cwd, &["add", name]);
            git(cwd, &["commit", "-m", name]);
            run_git_checked(cwd, &["rev-parse", "HEAD"]).unwrap()
        };
        let base = || review_base(repo.path(), &wt, &info.base_commit).unwrap();

        commit(&wt, "first.txt");
        assert_eq!(base(), info.base_commit);

        let main_head = commit(repo.path(), "main.txt");
        git(&wt, &["merge", "--no-edit", &main_head]);
        assert_eq!(base(), main_head);
        commit(repo.path(), "later.txt");
        assert_eq!(base(), main_head);

        // The main checkout already contains part of the task: show all of it anyway.
        git(repo.path(), &["merge", "--no-edit", &info.branch]);
        assert_eq!(base(), info.base_commit);
        commit(&wt, "second.txt");
        assert_eq!(base(), info.base_commit);

        // Main was rewritten to before the claim.
        git(repo.path(), &["checkout", "rewound"]);
        assert_eq!(base(), info.base_commit);
    }

    #[test]
    fn merge_conflict_auto_aborts_and_leaves_main_clean() {
        let repo = init_repo();
        let config = Config::default();

        let info = create(repo.path(), &config, "T002").unwrap();
        let wt_dir = repo.path().join(&info.path);

        fs::write(repo.path().join("README.md"), "main change\n").unwrap();
        git(repo.path(), &["add", "README.md"]);
        git(repo.path(), &["commit", "-m", "main edit"]);

        fs::write(wt_dir.join("README.md"), "branch change\n").unwrap();
        git(&wt_dir, &["add", "README.md"]);
        git(&wt_dir, &["commit", "-m", "branch edit"]);

        let result =
            merge_and_cleanup(repo.path(), &info.branch, &info.path, "T002", "Conflict").unwrap();
        match result {
            MergeResult::Conflict(details) => {
                assert!(details.contains("README.md"), "{details}");
            }
            MergeResult::Merged(_) => panic!("expected Conflict"),
        }

        assert!(!merge_in_progress(repo.path()).unwrap());
        assert!(is_clean(repo.path()).unwrap());
        assert!(wt_dir.exists());

        let err = remove(repo.path(), Some(&info.branch), Some(&info.path), false).unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert!(wt_dir.exists());
        git(repo.path(), &["show-ref", "--verify", "refs/heads/hc/t002"]);

        remove(repo.path(), Some(&info.branch), Some(&info.path), true).unwrap();
        assert!(!wt_dir.exists());
    }
}
