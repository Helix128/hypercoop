use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::Command,
};

use toml_edit::{DocumentMut, Item, Table, Value as TomlValue};

use crate::init;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckStatus {
    Optimal,
    Enabled,
    Available,
    Advisory,
    Unknown,
}

impl CheckStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Optimal => "optimal",
            Self::Enabled => "enabled",
            Self::Available => "available",
            Self::Advisory => "advisory",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdvisoryItem {
    pub(crate) label: String,
    pub(crate) status: CheckStatus,
    pub(crate) detail: String,
    pub(crate) hint: Option<String>,
}

pub(crate) fn tool_in_path(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| has_executable_in_dir(&dir, name))
}

#[cfg(not(windows))]
fn has_executable_in_dir(dir: &Path, name: &str) -> bool {
    let candidate = dir.join(name);
    fs::metadata(&candidate).is_ok_and(|meta| meta.is_file())
}

#[cfg(windows)]
fn has_executable_in_dir(dir: &Path, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let has_known_ext = [".exe", ".cmd", ".bat"]
        .iter()
        .any(|ext| lower.ends_with(ext));
    let suffixes: &[&str] = if has_known_ext {
        &[""]
    } else {
        &["", ".exe", ".cmd", ".bat"]
    };
    suffixes.iter().any(|suffix| {
        let candidate = dir.join(format!("{name}{suffix}"));
        fs::metadata(&candidate).is_ok_and(|meta| meta.is_file())
    })
}

pub(crate) fn inspect_filesystem(root: &Path) -> AdvisoryItem {
    let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    inspect_filesystem_os(&canonical)
}

#[cfg(target_os = "linux")]
fn inspect_filesystem_os(canonical: &Path) -> AdvisoryItem {
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "could not read /proc/mounts".into(),
            hint: None,
        };
    };
    let Some(fstype) = parse_proc_mounts(&mounts, canonical) else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "mount point not matched".into(),
            hint: None,
        };
    };
    classify_linux_fs(&fstype, canonical, is_wsl_kernel())
}

#[cfg(target_os = "macos")]
fn inspect_filesystem_os(canonical: &Path) -> AdvisoryItem {
    let Ok(output) = Command::new("mount").output() else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "could not run mount".into(),
            hint: None,
        };
    };
    if !output.status.success() {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "mount probe failed".into(),
            hint: None,
        };
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let Some(fstype) = parse_macos_mount(&text, canonical) else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "mount point not matched".into(),
            hint: None,
        };
    };
    if fstype.eq_ignore_ascii_case("apfs") {
        AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Optimal,
            detail: format!("{fstype} (CoW)"),
            hint: None,
        }
    } else {
        AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Advisory,
            detail: fstype,
            hint: Some("APFS provides fast, low-disk Copy-on-Write worktrees".into()),
        }
    }
}

#[cfg(windows)]
fn inspect_filesystem_os(canonical: &Path) -> AdvisoryItem {
    let Some(drive_root) = extract_windows_drive_root(canonical) else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "non-drive path".into(),
            hint: None,
        };
    };
    let Ok(output) = Command::new("fsutil")
        .args(["fsinfo", "volumeinfo", &drive_root])
        .output()
    else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "could not run fsutil".into(),
            hint: None,
        };
    };
    if !output.status.success() {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "fsutil volumeinfo unavailable".into(),
            hint: None,
        };
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let Some(fstype) = parse_windows_fsutil(&text) else {
        return AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: "filesystem type unknown".into(),
            hint: None,
        };
    };
    if fstype.eq_ignore_ascii_case("refs") {
        AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Optimal,
            detail: format!("{fstype} (CoW)"),
            hint: None,
        }
    } else if fstype.eq_ignore_ascii_case("ntfs") {
        AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Advisory,
            detail: fstype,
            hint: Some("consider a ReFS Dev Drive for fast, low-disk CoW worktrees".into()),
        }
    } else {
        AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: fstype,
            hint: None,
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn inspect_filesystem_os(_canonical: &Path) -> AdvisoryItem {
    AdvisoryItem {
        label: "filesystem".into(),
        status: CheckStatus::Unknown,
        detail: "unsupported platform probe".into(),
        hint: None,
    }
}

#[cfg(target_os = "linux")]
fn is_wsl_kernel() -> bool {
    fs::read_to_string("/proc/version")
        .map(|text| {
            let lower = text.to_ascii_lowercase();
            lower.contains("microsoft") || lower.contains("wsl")
        })
        .unwrap_or(false)
}

#[allow(dead_code)]
fn decode_mount_escapes(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

#[allow(dead_code)]
fn parse_proc_mounts(contents: &str, path: &Path) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in contents.lines() {
        let mut fields = line.split_whitespace();
        let Some(_) = fields.next() else {
            continue;
        };
        let Some(raw_mount) = fields.next() else {
            continue;
        };
        let Some(fstype) = fields.next() else {
            continue;
        };
        let mount = decode_mount_escapes(raw_mount);
        let mount_path = Path::new(&mount);
        if path.starts_with(mount_path) {
            let len = mount.len();
            if best.as_ref().is_none_or(|(best_len, _)| len >= *best_len) {
                best = Some((len, fstype.to_owned()));
            }
        }
    }
    best.map(|(_, fstype)| fstype)
}

#[allow(dead_code)]
fn classify_linux_fs(fstype: &str, canonical: &Path, is_wsl: bool) -> AdvisoryItem {
    match fstype {
        "btrfs" | "xfs" | "zfs" => AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Optimal,
            detail: format!("{fstype} (CoW)"),
            hint: None,
        },
        "9p" | "drvfs" => AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Advisory,
            detail: format!("{fstype} (WSL cross-FS)"),
            hint: Some(
                "WSL /mnt/* cross-FS I/O is slow; move repo to native Linux FS or Btrfs".into(),
            ),
        },
        _ if is_wsl && canonical.starts_with("/mnt/") => AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Advisory,
            detail: format!("{fstype} (WSL /mnt/*)"),
            hint: Some(
                "WSL /mnt/* cross-FS I/O is slow; move repo to native Linux FS or Btrfs".into(),
            ),
        },
        "ext4" | "tmpfs" | "overlay" | "f2fs" | "ext3" | "ext2" => AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Advisory,
            detail: fstype.to_owned(),
            hint: Some(
                "Btrfs (or ReFS Dev Drive on Windows) enables fast, low-disk CoW worktrees".into(),
            ),
        },
        _ => AdvisoryItem {
            label: "filesystem".into(),
            status: CheckStatus::Unknown,
            detail: fstype.to_owned(),
            hint: None,
        },
    }
}

#[allow(dead_code)]
fn parse_macos_mount(contents: &str, path: &Path) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in contents.lines() {
        let Some((_, rest)) = line.split_once(" on ") else {
            continue;
        };
        let Some((mount_raw, attrs)) = rest.rsplit_once(" (") else {
            continue;
        };
        let fstype = attrs
            .trim_end_matches(')')
            .split(',')
            .next()
            .map(str::trim)
            .unwrap_or_default();
        if fstype.is_empty() {
            continue;
        }
        let mount_path = Path::new(mount_raw);
        if path.starts_with(mount_path) {
            let len = mount_raw.len();
            if best.as_ref().is_none_or(|(best_len, _)| len >= *best_len) {
                best = Some((len, fstype.to_owned()));
            }
        }
    }
    best.map(|(_, fstype)| fstype)
}

#[allow(dead_code)]
fn extract_windows_drive_root(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:\\", bytes[0] as char))
    } else {
        None
    }
}

#[allow(dead_code)]
fn parse_windows_fsutil(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some((key, value)) = line.split_once(':')
            && key.trim().eq_ignore_ascii_case("File System Name")
        {
            let fs_name = value.trim();
            if !fs_name.is_empty() {
                return Some(fs_name.to_owned());
            }
        }
    }
    None
}

pub(crate) fn inspect_caches(root: &Path) -> Vec<AdvisoryItem> {
    let has_rust = root.join("Cargo.toml").is_file();
    let has_node = root.join("package.json").is_file();
    let has_python =
        root.join("pyproject.toml").is_file() || root.join("requirements.txt").is_file();

    let mut items = Vec::new();
    if has_rust {
        items.push(inspect_rust_cache(root));
    }
    if has_node {
        items.push(inspect_node_cache(root));
    }
    if has_python {
        items.push(inspect_python_cache(root));
    }
    if items.is_empty() {
        for (tool, hint) in [
            (
                "sccache",
                "install sccache for shared Rust compilation cache",
            ),
            ("pnpm", "install pnpm for hardlinked Node package store"),
            ("uv", "install uv for hardlinked Python package cache"),
        ] {
            if tool_in_path(tool) {
                items.push(AdvisoryItem {
                    label: format!("cache ({tool})"),
                    status: CheckStatus::Available,
                    detail: format!("{tool} in PATH"),
                    hint: None,
                });
            } else {
                items.push(AdvisoryItem {
                    label: format!("cache ({tool})"),
                    status: CheckStatus::Advisory,
                    detail: format!("{tool} not in PATH"),
                    hint: Some(hint.into()),
                });
            }
        }
    }
    items
}

fn configured_rustc_wrapper(root: &Path) -> Option<String> {
    if let Ok(env_wrapper) = env::var("RUSTC_WRAPPER") {
        let trimmed = env_wrapper.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    for rel in [".cargo/config.toml", ".cargo/config"] {
        let path = root.join(rel);
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = source.parse::<DocumentMut>() else {
            continue;
        };
        if let Some(wrapper) = doc
            .get("build")
            .and_then(|item| item.as_table_like())
            .and_then(|table| table.get("rustc-wrapper"))
            .and_then(|item| item.as_str())
        {
            let trimmed = wrapper.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn inspect_rust_cache(root: &Path) -> AdvisoryItem {
    let has_sccache = tool_in_path("sccache");
    let wrapper = configured_rustc_wrapper(root);
    match wrapper {
        Some(w) => {
            let is_sccache = Path::new(&w)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("sccache"));
            if is_sccache && !has_sccache {
                AdvisoryItem {
                    label: "rust cache".into(),
                    status: CheckStatus::Advisory,
                    detail: format!("rustc-wrapper = {w}, but sccache not in PATH"),
                    hint: Some("install sccache or unset rustc-wrapper".into()),
                }
            } else {
                AdvisoryItem {
                    label: "rust cache".into(),
                    status: CheckStatus::Enabled,
                    detail: format!("rustc-wrapper = {w}"),
                    hint: None,
                }
            }
        }
        None if has_sccache => AdvisoryItem {
            label: "rust cache".into(),
            status: CheckStatus::Available,
            detail: "sccache in PATH (unconfigured)".into(),
            hint: Some(
                "run hypercoop setup --target <target> --optimize or set RUSTC_WRAPPER=sccache"
                    .into(),
            ),
        },
        None => AdvisoryItem {
            label: "rust cache".into(),
            status: CheckStatus::Advisory,
            detail: "sccache not found".into(),
            hint: Some("install sccache for shared Rust compilation cache".into()),
        },
    }
}

fn inspect_node_cache(root: &Path) -> AdvisoryItem {
    let has_pnpm = tool_in_path("pnpm");
    let has_pnpm_lock = root.join("pnpm-lock.yaml").is_file();
    let other_locks: Vec<&str> = ["package-lock.json", "yarn.lock", "bun.lockb", "bun.lock"]
        .into_iter()
        .filter(|name| root.join(name).is_file())
        .collect();

    let lock_note = if other_locks.is_empty() {
        String::new()
    } else {
        format!(" (detected {})", other_locks.join(", "))
    };

    if has_pnpm && has_pnpm_lock {
        AdvisoryItem {
            label: "node cache".into(),
            status: CheckStatus::Enabled,
            detail: format!("pnpm + pnpm-lock.yaml{lock_note}"),
            hint: None,
        }
    } else if has_pnpm {
        AdvisoryItem {
            label: "node cache".into(),
            status: CheckStatus::Available,
            detail: format!("pnpm in PATH{lock_note}"),
            hint: Some("pnpm uses a global hardlink store to deduplicate node_modules".into()),
        }
    } else {
        AdvisoryItem {
            label: "node cache".into(),
            status: CheckStatus::Advisory,
            detail: format!("pnpm not found{lock_note}"),
            hint: Some("install pnpm for a global hardlink store across worktrees".into()),
        }
    }
}

fn inspect_python_cache(root: &Path) -> AdvisoryItem {
    let has_uv = tool_in_path("uv");
    let has_uv_lock = root.join("uv.lock").is_file();
    if has_uv && has_uv_lock {
        AdvisoryItem {
            label: "python cache".into(),
            status: CheckStatus::Enabled,
            detail: "uv + uv.lock".into(),
            hint: None,
        }
    } else if has_uv {
        AdvisoryItem {
            label: "python cache".into(),
            status: CheckStatus::Available,
            detail: "uv in PATH (hardlink cache)".into(),
            hint: None,
        }
    } else {
        AdvisoryItem {
            label: "python cache".into(),
            status: CheckStatus::Advisory,
            detail: "uv not found".into(),
            hint: Some("install uv for fast hardlinked Python package caches".into()),
        }
    }
}

pub(crate) fn inspect_worktrees(root: &Path) -> Option<AdvisoryItem> {
    if !hypercoop::worktree::is_git_repo(root).unwrap_or(false) {
        return None;
    }
    let Ok(output) = Command::new("git")
        .current_dir(root)
        .args(["worktree", "list", "--porcelain"])
        .output()
    else {
        return Some(AdvisoryItem {
            label: "git worktrees".into(),
            status: CheckStatus::Unknown,
            detail: "could not run git worktree list".into(),
            hint: None,
        });
    };
    if !output.status.success() {
        return Some(AdvisoryItem {
            label: "git worktrees".into(),
            status: CheckStatus::Unknown,
            detail: "git worktree list failed".into(),
            hint: None,
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (total, prunable) = parse_worktree_porcelain(&text);
    if prunable > 0 {
        Some(AdvisoryItem {
            label: "git worktrees".into(),
            status: CheckStatus::Advisory,
            detail: format!("{total} total, {prunable} prunable"),
            hint: Some(
                "run git worktree prune (or hypercoop setup --target <target> --optimize)".into(),
            ),
        })
    } else {
        Some(AdvisoryItem {
            label: "git worktrees".into(),
            status: CheckStatus::Enabled,
            detail: format!("{total} active, 0 prunable"),
            hint: None,
        })
    }
}

fn parse_worktree_porcelain(output: &str) -> (usize, usize) {
    let mut total = 0usize;
    let mut prunable = 0usize;
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("worktree ") {
            total += 1;
        } else if trimmed == "prunable" || trimmed.starts_with("prunable ") {
            prunable += 1;
        }
    }
    (total, prunable)
}

pub fn print_advisory(root: &Path) {
    let mut items = vec![inspect_filesystem(root)];
    items.extend(inspect_caches(root));
    if let Some(wt) = inspect_worktrees(root) {
        items.push(wt);
    }

    println!("Optimizations (advisory):");
    for item in items {
        let status = item.status.as_str();
        match item.hint {
            Some(hint) => println!("  {}: {status} ({}) -- {hint}", item.label, item.detail),
            None => println!("  {}: {status} ({})", item.label, item.detail),
        }
    }
}

pub fn run_optimize(root: &Path, dry_run: bool, force: bool) {
    println!("Optimizations:");
    println!(
        "  rust (.cargo/config.toml): {}",
        optimize_rust_cargo_config(root, dry_run, force)
    );
    println!("  git worktrees: {}", optimize_git_worktrees(root, dry_run));
}

enum CargoConfigUpdate {
    AlreadyOptimal,
    Skipped(String),
    Updated(String),
}

fn plan_cargo_config_update(before: Option<&str>, force: bool) -> CargoConfigUpdate {
    let mut doc = match before.unwrap_or("").parse::<DocumentMut>() {
        Ok(doc) => doc,
        Err(_) => return CargoConfigUpdate::Skipped("could not parse .cargo/config.toml".into()),
    };

    if let Some(build_item) = doc.get("build") {
        if !build_item.is_table_like() && !force {
            return CargoConfigUpdate::Skipped(
                "build is not a table in .cargo/config.toml; use --force to replace".into(),
            );
        }
        if let Some(existing) = build_item
            .as_table_like()
            .and_then(|table| table.get("rustc-wrapper"))
        {
            if existing.as_str() == Some("sccache") {
                return CargoConfigUpdate::AlreadyOptimal;
            }
            if !force {
                return CargoConfigUpdate::Skipped(
                    "build.rustc-wrapper already configured; use --force to replace".into(),
                );
            }
        }
    }

    if !doc.get("build").is_some_and(Item::is_table_like) {
        doc.insert("build", Item::Table(Table::new()));
    }
    let build_table = doc
        .get_mut("build")
        .and_then(Item::as_table_like_mut)
        .expect("build is a table");
    let mut new_val = TomlValue::from("sccache");
    if let Some(existing_val) = build_table.get("rustc-wrapper").and_then(Item::as_value) {
        *new_val.decor_mut() = existing_val.decor().clone();
    }
    build_table.insert("rustc-wrapper", Item::Value(new_val));

    let mut rendered = doc.to_string();
    if before.is_some_and(|source| {
        source
            .split_once('\n')
            .is_some_and(|(first, _)| first.ends_with('\r'))
    }) {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    CargoConfigUpdate::Updated(rendered)
}

fn optimize_rust_cargo_config(root: &Path, dry_run: bool, force: bool) -> String {
    if !root.join("Cargo.toml").is_file() {
        return "skipped (no Cargo.toml)".into();
    }
    if !tool_in_path("sccache") {
        return "skipped (sccache not found in PATH; install sccache for shared Rust cache)".into();
    }

    let path = root.join(".cargo/config.toml");
    if let Err(err) = init::checked_parents(&path) {
        return format!("skipped ({err})");
    }
    let before = match fs::symlink_metadata(&path) {
        Ok(entry) if !entry.is_file() || init::is_link(&entry) => {
            return "skipped (.cargo/config.toml is not a regular file)".into();
        }
        Ok(_) => match fs::read_to_string(&path) {
            Ok(source) => Some(source),
            Err(err) => return format!("skipped (could not read .cargo/config.toml: {err})"),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return format!("skipped (.cargo/config.toml: {err})"),
    };

    let rendered = match plan_cargo_config_update(before.as_deref(), force) {
        CargoConfigUpdate::AlreadyOptimal => return "already optimal".into(),
        CargoConfigUpdate::Skipped(reason) => return format!("skipped ({reason})"),
        CargoConfigUpdate::Updated(rendered) => rendered,
    };

    if dry_run {
        return "would apply (set [build] rustc-wrapper = \"sccache\")".into();
    }

    let parent = path.parent().expect(".cargo/config.toml has parent");
    if let Err(err) = fs::create_dir_all(parent) {
        return format!("skipped (could not create .cargo: {err})");
    }
    let mut temp = match tempfile::NamedTempFile::new_in(parent) {
        Ok(temp) => temp,
        Err(err) => return format!("skipped ({err})"),
    };
    if let Err(err) = temp.write_all(rendered.as_bytes()) {
        return format!("skipped ({err})");
    }
    if let Some(entry) = fs::symlink_metadata(&path)
        .ok()
        .filter(|entry| entry.is_file() && !init::is_link(entry))
    {
        let _ = temp.as_file().set_permissions(entry.permissions());
    }
    match temp.persist(&path) {
        Ok(_) => "applied (set [build] rustc-wrapper = \"sccache\")".into(),
        Err(err) => format!("skipped ({})", err.error),
    }
}

fn optimize_git_worktrees(root: &Path, dry_run: bool) -> String {
    if !hypercoop::worktree::is_git_repo(root).unwrap_or(false) {
        return "skipped (no .git directory)".into();
    }
    let Ok(output) = Command::new("git")
        .current_dir(root)
        .args(["worktree", "list", "--porcelain"])
        .output()
    else {
        return "skipped (could not run git worktree list)".into();
    };
    if !output.status.success() {
        return "skipped (git worktree list failed)".into();
    }
    let (_, prunable) = parse_worktree_porcelain(&String::from_utf8_lossy(&output.stdout));
    if prunable == 0 {
        return "already optimal".into();
    }
    if dry_run {
        return format!("would apply (git worktree prune for {prunable} prunable worktrees)");
    }
    match Command::new("git")
        .current_dir(root)
        .args(["worktree", "prune"])
        .output()
    {
        Ok(out) if out.status.success() => {
            format!("applied (pruned {prunable} prunable worktrees)")
        }
        Ok(out) => format!(
            "skipped (git worktree prune failed: {})",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
        Err(err) => format!("skipped ({err})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_proc_mounts_and_classifies_filesystems() {
        let mounts = "\n   \n\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
/dev/sda1 /mnt/c 9p rw,dirsync,aname=drvfs 0 0
/dev/nvme0n1p3 /home/user/btrfs\\040space btrfs rw,relatime 0 0
";
        assert_eq!(
            parse_proc_mounts(mounts, Path::new("/home/user/project")).as_deref(),
            Some("ext4")
        );
        assert_eq!(
            parse_proc_mounts(mounts, Path::new("/mnt/c/Users/dev/repo")).as_deref(),
            Some("9p")
        );
        assert_eq!(
            parse_proc_mounts(mounts, Path::new("/home/user/btrfs space/repo")).as_deref(),
            Some("btrfs")
        );

        let btrfs = classify_linux_fs("btrfs", Path::new("/home/user/repo"), false);
        assert_eq!(btrfs.status, CheckStatus::Optimal);
        assert!(btrfs.hint.is_none());

        let wsl = classify_linux_fs("9p", Path::new("/mnt/c/repo"), true);
        assert_eq!(wsl.status, CheckStatus::Advisory);
        assert!(wsl.hint.as_deref().unwrap().contains("WSL /mnt/*"));

        let ext4 = classify_linux_fs("ext4", Path::new("/home/user/repo"), false);
        assert_eq!(ext4.status, CheckStatus::Advisory);
        assert!(ext4.hint.as_deref().unwrap().contains("Btrfs"));
    }

    #[test]
    fn parses_macos_mount_and_windows_fsutil_outputs() {
        let mac_mounts = "\
/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)
/dev/disk4s1 on /Volumes/External (exfat, local, nodev, nosuid)
";
        assert_eq!(
            parse_macos_mount(mac_mounts, Path::new("/Users/dev/repo")).as_deref(),
            Some("apfs")
        );
        assert_eq!(
            parse_macos_mount(mac_mounts, Path::new("/Volumes/External/repo")).as_deref(),
            Some("exfat")
        );

        assert_eq!(
            extract_windows_drive_root(Path::new(r"\\?\D:\Projects\repo")).as_deref(),
            Some(r"D:\")
        );
        let fsutil = "\
Volume Serial Number :       0x1234abcd
File System Name :           ReFS
Component Length :           255
";
        assert_eq!(parse_windows_fsutil(fsutil).as_deref(), Some("ReFS"));
    }

    #[test]
    fn parses_git_worktree_porcelain_and_counts_prunable() {
        let porcelain = "\
worktree /repo
HEAD abc123
branch refs/heads/main

worktree /repo/.hypercoop/worktrees/T001
HEAD def456
branch refs/heads/hc/t001

worktree /repo/.hypercoop/worktrees/T002
HEAD 999888
branch refs/heads/hc/t002
prunable gitdir file points to non-existent location
";
        assert_eq!(parse_worktree_porcelain(porcelain), (3, 1));
    }

    #[test]
    fn detects_stacks_and_lockfiles_for_caches() {
        let empty = tempfile::tempdir().unwrap();
        let global_items = inspect_caches(empty.path());
        assert_eq!(global_items.len(), 3);

        let node = tempfile::tempdir().unwrap();
        fs::write(node.path().join("package.json"), "{}").unwrap();
        fs::write(node.path().join("package-lock.json"), "{}").unwrap();
        let node_items = inspect_caches(node.path());
        assert_eq!(node_items.len(), 1);
        assert_eq!(node_items[0].label, "node cache");
        assert!(node_items[0].detail.contains("package-lock.json"));

        let python = tempfile::tempdir().unwrap();
        fs::write(python.path().join("pyproject.toml"), "[project]\n").unwrap();
        let py_items = inspect_caches(python.path());
        assert_eq!(py_items.len(), 1);
        assert_eq!(py_items[0].label, "python cache");
    }

    #[test]
    fn optimize_cargo_config_preserves_comments_and_respects_existing_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let original = "# Keep comment\r\n[build]\r\ntarget-dir = \"target\"  # keep\r\n";
        let CargoConfigUpdate::Updated(updated) = plan_cargo_config_update(Some(original), false)
        else {
            panic!("expected Updated");
        };
        assert!(updated.contains("# Keep comment\r\n"));
        assert!(updated.contains("target-dir = \"target\"  # keep\r\n"));
        assert!(updated.contains("rustc-wrapper = \"sccache\""));
        assert!(!updated.replace("\r\n", "").contains('\n'));

        assert!(matches!(
            plan_cargo_config_update(Some(&updated), false),
            CargoConfigUpdate::AlreadyOptimal
        ));

        let custom = "[build]\nrustc-wrapper = \"custom-cc\" # keep comment\n";
        assert!(matches!(
            plan_cargo_config_update(Some(custom), false),
            CargoConfigUpdate::Skipped(_)
        ));
        let CargoConfigUpdate::Updated(forced) = plan_cargo_config_update(Some(custom), true)
        else {
            panic!("expected forced Updated");
        };
        assert!(forced.contains("rustc-wrapper = \"sccache\" # keep comment"));

        assert!(matches!(
            plan_cargo_config_update(Some("[broken"), false),
            CargoConfigUpdate::Skipped(_)
        ));

        let bin = tempfile::tempdir().unwrap();
        let sccache_name = if cfg!(windows) {
            "sccache.exe"
        } else {
            "sccache"
        };
        fs::write(bin.path().join(sccache_name), "").unwrap();
        assert!(!has_executable_in_dir(dir.path(), "nonexistent_tool_xyz"));
        assert!(has_executable_in_dir(bin.path(), "sccache"));

        let no_cargo = tempfile::tempdir().unwrap();
        assert_eq!(
            optimize_rust_cargo_config(no_cargo.path(), false, false),
            "skipped (no Cargo.toml)"
        );
    }
}
