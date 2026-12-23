use std::{
    collections::BTreeMap,
    fs::{self, Metadata},
    io::{self, Write},
    path::Path,
};

use hypercoop::{
    config::{self, Config, WorkflowMode},
    worktree,
};

use crate::{
    emitters::{self, BEGIN_MARKER, END_MARKER, Output, Target},
    installed::{self, Record},
    plugin, uninstall,
};

const CLAUDE_BLOCK: &str = ".claude/CLAUDE.md";

const HOOK: &str = ".git/hooks/pre-commit";
const HOOK_CONTENT: &str = "#!/bin/sh\nexec hypercoop validate\n";

/// SHA-256 (with CRLF read as LF) of every `discovery/SKILL.md` that was ever shipped,
/// under the name the skill had before `hypercoop-discovery`.
const SHIPPED_DISCOVERY: [&str; 3] = [
    "29c3bf87237df126bbcfd2ec4d0ff4c7454b0d688781d0772f292ac2cb49a5e7",
    "b64cea88d7b6a44f7354405949b3a4ce00e409f66bcde51b52d4f38d23bcb876",
    "dfe1cf82066787f3a6c57dac90b58455fad163c3a21c7a80b2182113089cac06",
];

enum Action {
    Create,
    Unchanged,
    Update { previous: Vec<u8>, updated: String },
    Delete { previous: Vec<u8> },
    Preserve,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub created: usize,
    pub unchanged: usize,
    pub updated: usize,
    pub preserved: usize,
    pub removed: usize,
    /// Leftover files from an earlier version that are still on disk.
    pub leftover: Vec<String>,
    /// What stays although a newer setup would take it out.
    pub notes: Vec<String>,
}

pub fn run(
    target: Target,
    mode: Option<WorkflowMode>,
    force: bool,
    with_git_hook: bool,
) -> Result<(), String> {
    let summary = run_in(Path::new("."), target, mode, force, with_git_hook)?;
    print_summary(&summary, force);
    Ok(())
}

pub(crate) fn run_in(
    root: &Path,
    target: Target,
    mode: Option<WorkflowMode>,
    force: bool,
    with_git_hook: bool,
) -> Result<Summary, String> {
    let config = config::load(root)?;
    let mut outputs =
        emitters::render_with_mode(target, mode.unwrap_or(WorkflowMode::Auto), &config)?;
    if with_git_hook {
        if !metadata_at(&root.join(".git"), Path::new(".git"))?
            .is_some_and(|entry| entry.is_dir() && !is_link(&entry))
        {
            return Err(
                "--with-git-hook requires a real .git/ directory in the current folder".into(),
            );
        }
        outputs.insert(
            HOOK.into(),
            Output {
                content: HOOK_CONTENT.into(),
                protected: false,
            },
        );
    }

    apply(root, outputs, mode, force, None, false)
}

/// Writes rules, skills and agent profiles under `home` instead of a project.
pub(crate) fn run_global_in(home: &Path, target: Target, force: bool) -> Result<Summary, String> {
    let mut record = installed::load(home);
    let outputs = emitters::render_global(target)?;
    // Claude Code loads the rules file by itself; with the plugin folder in place the block would
    // only repeat it.
    let drop_block = plugin::in_place(home);
    let summary = apply(home, outputs, None, force, Some(&mut record), drop_block)?;
    installed::save(home, &record)?;
    Ok(summary)
}

pub fn run_global(target: Target, force: bool) -> Result<(), String> {
    let summary = run_global_in(&crate::setup::home()?, target, force)?;
    print_summary(&summary, force);
    Ok(())
}

fn print_summary(summary: &Summary, force: bool) {
    let removed = match summary.removed {
        0 => String::new(),
        count => format!(" | removed: {count}"),
    };
    println!(
        "created: {} | unchanged: {} | updated: {} | preserved: {}{removed}",
        summary.created, summary.unchanged, summary.updated, summary.preserved
    );
    for note in &summary.notes {
        println!("{note}");
    }
    if !summary.leftover.is_empty() {
        println!("{}", leftover_notice(&summary.leftover, force));
    }
}

fn leftover_notice(paths: &[String], force: bool) -> String {
    let advice = if force {
        "It could not be removed, so delete it yourself"
    } else {
        "Run init again with --force to remove it"
    };
    format!(
        "leftover skill from an earlier version: {}. {advice}",
        paths.join(", ")
    )
}

/// True only for a regular file, reached without links, whose content we shipped.
fn is_shipped_discovery(root: &Path, relative: &str) -> bool {
    use sha2::{Digest, Sha256};
    let relative = Path::new(relative);
    let path = root.join(relative);
    if checked_relative_parents(root, relative).is_err()
        || !matches!(metadata_at(&path, relative), Ok(Some(entry)) if entry.is_file() && !is_link(&entry))
    {
        return false;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let digest: String = Sha256::digest(text.replace("\r\n", "\n"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    SHIPPED_DISCOVERY.contains(&digest.as_str())
}

fn apply(
    root: &Path,
    outputs: emitters::Outputs,
    mode: Option<WorkflowMode>,
    force: bool,
    record: Option<&mut Record>,
    drop_block: bool,
) -> Result<Summary, String> {
    // A record is only kept for global files; projects are never refreshed or removed.
    let project = record.is_none();
    let approval = root.join(".hypercoop/approval.toml");
    let mut summary = Summary {
        preserved: usize::from(project && fs::symlink_metadata(approval).is_ok()),
        ..Summary::default()
    };
    let mut writes = Vec::new();
    let mut conflicts = Vec::new();
    let mut left_out = Vec::new();
    // The files that cannot be written, by the reason.
    let mut closed = BTreeMap::<String, Vec<String>>::new();
    let mut block_stays = false;
    for (path_str, output) in &outputs {
        let rel_path = Path::new(path_str);
        let disk_path = root.join(rel_path);
        if path_str == config::CONFIG_PATH {
            match preflight_config(root, &disk_path, rel_path, mode, force) {
                Ok(Action::Preserve) => summary.preserved += 1,
                Ok(Action::Unchanged) => summary.unchanged += 1,
                Ok(action) => writes.push((path_str.clone(), action)),
                Err(error) => conflicts.push(error),
            }
            continue;
        }
        let owned = |digest: &str| {
            record
                .as_deref()
                .is_some_and(|record| record.owns(path_str, digest))
        };
        let action_result = if drop_block && path_str == CLAUDE_BLOCK {
            match preflight_drop(root, &disk_path, rel_path, &output.content, force, &record) {
                Ok(None) => continue,
                Ok(Some(Action::Preserve)) => {
                    block_stays = true;
                    summary.notes.push(format!(
                        "{}: the Hypercoop block stays, you edited it (--force removes it)",
                        disk_path.display()
                    ));
                    Ok(Action::Preserve)
                }
                Ok(Some(action)) => Ok(action),
                Err(error) => Err(error),
            }
        } else if is_managed_block_path(rel_path) {
            preflight_managed(root, &disk_path, rel_path, &output.content, force, &owned)
        } else {
            preflight(root, &disk_path, rel_path, output, force, &owned)
        };
        if !project
            && !matches!(action_result, Ok(Action::Unchanged))
            && let Some(reason) = plugin::skill_closed(root, path_str)
        {
            let files = closed.entry(reason).or_default();
            files.push(disk_path.display().to_string());
            left_out.push(path_str);
            continue;
        }
        match action_result {
            Ok(Action::Preserve) => summary.preserved += 1,
            Ok(Action::Unchanged) => summary.unchanged += 1,
            Ok(action) => writes.push((path_str.clone(), action)),
            Err(error) => conflicts.push(error),
        }
    }
    for (reason, files) in closed {
        summary
            .notes
            .push(format!("Left out, because {reason}: {}", files.join(", ")));
    }
    let mut legacy: Vec<String> = outputs
        .keys()
        .filter_map(|path| path.strip_suffix("/hypercoop-discovery/SKILL.md"))
        .map(|skills| format!("{skills}/discovery/SKILL.md"))
        .collect();
    legacy.retain(|path| is_shipped_discovery(root, path));
    if !conflicts.is_empty() {
        if !force && !legacy.is_empty() {
            conflicts.push(leftover_notice(&legacy, force));
        }
        return Err(conflicts.join("\n"));
    }

    if let Some(record) = record {
        for (path, output) in &outputs {
            if left_out.contains(&path) {
                continue;
            }
            if drop_block && path == CLAUDE_BLOCK {
                // An edited block stays recorded, to be recognised later.
                if !block_stays {
                    record.files.remove(path);
                    record.preexisting.remove(path);
                }
                continue;
            }
            let managed = is_managed_block_path(Path::new(path));
            let digest = if managed {
                installed::block_digest(&output.content)
            } else {
                installed::digest(output.content.as_bytes())
            };
            record.files.insert(path.clone(), digest);
        }
        for (path, action) in &writes {
            if !is_managed_block_path(Path::new(path)) || (drop_block && path == CLAUDE_BLOCK) {
                continue;
            }
            match action {
                Action::Create => {
                    record.preexisting.remove(path);
                }
                Action::Update { previous, .. }
                    if !String::from_utf8_lossy(previous).contains(BEGIN_MARKER) =>
                {
                    record.preexisting.insert(path.clone());
                }
                _ => {}
            }
        }
    }

    // The block goes only after the rules file is there.
    writes.sort_by_key(|(path, _)| drop_block && path == CLAUDE_BLOCK);

    let mut staged = Vec::new();
    for (path_str, action) in writes {
        let rel_path = Path::new(&path_str);
        let disk_path = root.join(rel_path);
        if matches!(action, Action::Delete { .. }) {
            staged.push((path_str, action, None));
            continue;
        }
        let parent = disk_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(root);
        checked_relative_parents(root, rel_path)?;
        fs::create_dir_all(parent).map_err(|err| at(rel_path, err))?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(parent).map_err(|err| at(rel_path, err))?;
        let bytes_to_write = match &action {
            Action::Create => outputs[&path_str].content.as_bytes(),
            Action::Update { updated, .. } => updated.as_bytes(),
            _ => unreachable!(),
        };
        temporary
            .write_all(bytes_to_write)
            .map_err(|err| at(rel_path, err))?;
        #[cfg(unix)]
        if rel_path == Path::new(HOOK) {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(|err| at(rel_path, err))?;
        }
        staged.push((path_str, action, Some(temporary)));
    }
    // shortcut: atomic publication per file, add a transaction journal if recovery across files is required.
    for (path_str, action, temporary) in staged {
        let rel_path = Path::new(&path_str);
        let disk_path = root.join(rel_path);
        checked_relative_parents(root, rel_path)?;
        // A block goes into or out of a file that the user shares with us.
        if !project && is_managed_block_path(rel_path) {
            installed::keep_copy(root, &path_str)?;
        }
        let unchanged = |previous: &[u8]| -> Result<(), String> {
            if !metadata_at(&disk_path, rel_path)?
                .is_some_and(|entry| entry.is_file() && !is_link(&entry))
                || fs::read(&disk_path).map_err(|err| at(rel_path, err))? != previous
            {
                return Err(at(rel_path, "changed since preflight"));
            }
            Ok(())
        };
        match action {
            Action::Create => {
                temporary
                    .unwrap()
                    .persist_noclobber(&disk_path)
                    .map_err(|err| at(rel_path, err))?;
                summary.created += 1;
            }
            Action::Update { previous, .. } => {
                unchanged(&previous)?;
                temporary
                    .unwrap()
                    .persist(&disk_path)
                    .map_err(|err| at(rel_path, err))?;
                summary.updated += 1;
            }
            Action::Delete { previous } => {
                unchanged(&previous)?;
                fs::remove_file(&disk_path).map_err(|err| at(rel_path, err))?;
                summary.removed += 1;
            }
            _ => unreachable!(),
        }
    }

    // Only now that the replacement is in place. A failed removal is not an error.
    for path in legacy {
        if !is_shipped_discovery(root, &path) {
            continue;
        }
        let disk_path = root.join(&path);
        if force && fs::remove_file(&disk_path).is_ok() {
            summary.removed += 1;
            if let Some(folder) = disk_path.parent() {
                // Fails, as intended, when the folder holds anything else.
                let _ = fs::remove_dir(folder);
            }
        } else {
            summary.leftover.push(path);
        }
    }

    if project {
        worktree::ensure_git_exclude(root)?;
    }

    Ok(summary)
}

fn preflight_config(
    root: &Path,
    disk_path: &Path,
    rel_path: &Path,
    mode: Option<WorkflowMode>,
    force: bool,
) -> Result<Action, String> {
    checked_relative_parents(root, rel_path)?;
    let Some(entry) = metadata_at(disk_path, rel_path)? else {
        return Ok(Action::Create);
    };
    if !entry.is_file() || is_link(&entry) {
        return Err(at(rel_path, "the destination must be a regular file"));
    }
    let Some(requested) = mode else {
        return Ok(Action::Preserve);
    };
    let existing_cfg = config::load(root)?;
    if existing_cfg.mode == requested {
        return Ok(Action::Preserve);
    }
    if !force {
        return Err(at(
            rel_path,
            "mode differs from --mode; use --force to update it",
        ));
    }
    if entry.permissions().readonly() {
        return Err(at(rel_path, "the file is read-only"));
    }
    let existing_bytes = fs::read(disk_path).map_err(|err| at(rel_path, err))?;
    let updated_cfg = Config {
        mode: requested,
        ..existing_cfg
    };
    let serialized = toml::to_string(&updated_cfg).map_err(|err| at(rel_path, err))?;
    Ok(Action::Update {
        previous: existing_bytes,
        updated: serialized,
    })
}

pub(crate) fn is_managed_block_path(path: &Path) -> bool {
    [
        "AGENTS.md",
        "CLAUDE.md",
        ".codex/AGENTS.md",
        ".claude/CLAUDE.md",
    ]
    .iter()
    .any(|managed| path == Path::new(managed))
}

pub(crate) fn parse_managed_block(content: &str) -> Result<Option<(usize, usize)>, &'static str> {
    let begin_count = content.match_indices(BEGIN_MARKER).count();
    let end_count = content.match_indices(END_MARKER).count();
    if begin_count == 0 && end_count == 0 {
        return Ok(None);
    }
    if begin_count != 1 || end_count != 1 {
        return Err("malformed hypercoop markers (expected a single BEGIN/END block)");
    }
    let begin_pos = content.find(BEGIN_MARKER).unwrap();
    let end_pos = content.find(END_MARKER).unwrap();
    if begin_pos >= end_pos {
        return Err("malformed hypercoop markers (END precedes BEGIN)");
    }
    let begin_at_line_start = begin_pos == 0 || content.as_bytes()[begin_pos - 1] == b'\n';
    let after_begin = &content[begin_pos + BEGIN_MARKER.len()..];
    let begin_eol_ok = after_begin.starts_with('\n') || after_begin.starts_with("\r\n");
    let end_at_line_start = end_pos > 0 && content.as_bytes()[end_pos - 1] == b'\n';
    let after_end = &content[end_pos + END_MARKER.len()..];
    let end_eol_len = if after_end.starts_with("\r\n") {
        Some(2)
    } else if after_end.starts_with('\n') {
        Some(1)
    } else if after_end.is_empty() {
        Some(0)
    } else {
        None
    };
    let Some(eol_len) = end_eol_len else {
        return Err("malformed hypercoop markers (markers must be on their own lines)");
    };
    if !begin_at_line_start || !begin_eol_ok || !end_at_line_start {
        return Err("malformed hypercoop markers (markers must be on their own lines)");
    }
    Ok(Some((begin_pos, end_pos + END_MARKER.len() + eol_len)))
}

fn preflight_managed(
    root: &Path,
    disk_path: &Path,
    rel_path: &Path,
    expected_block: &str,
    force: bool,
    owned: &dyn Fn(&str) -> bool,
) -> Result<Action, String> {
    checked_relative_parents(root, rel_path)?;
    let Some(entry) = metadata_at(disk_path, rel_path)? else {
        return Ok(Action::Create);
    };
    if !entry.is_file() || is_link(&entry) {
        return Err(at(rel_path, "the destination must be a regular file"));
    }
    let existing_bytes = fs::read(disk_path).map_err(|err| at(rel_path, err))?;
    let existing_str = std::str::from_utf8(&existing_bytes)
        .map_err(|_| at(rel_path, "the existing file is not valid UTF-8"))?;
    let parsed = parse_managed_block(existing_str).map_err(|err| at(rel_path, err))?;

    let eol = if existing_str.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let formatted_block = expected_block.replace("\r\n", "\n").replace('\n', eol);

    match parsed {
        None => {
            if entry.permissions().readonly() {
                return Err(at(rel_path, "the file is read-only"));
            }
            let updated = if existing_str.is_empty() {
                formatted_block
            } else {
                format!("{existing_str}{eol}{formatted_block}")
            };
            Ok(Action::Update {
                previous: existing_bytes,
                updated,
            })
        }
        Some((start, end)) => {
            let current_slice = &existing_str[start..end];
            if same_content(current_slice.as_bytes(), expected_block) {
                return Ok(Action::Unchanged);
            }
            if !force && !owned(&installed::block_digest(current_slice)) {
                return Err(at(
                    rel_path,
                    "the existing hypercoop block differs. Use --force to replace it",
                ));
            }
            if entry.permissions().readonly() {
                return Err(at(rel_path, "the file is read-only"));
            }
            let updated = format!(
                "{}{}{}",
                &existing_str[..start],
                formatted_block,
                &existing_str[end..]
            );
            Ok(Action::Update {
                previous: existing_bytes,
                updated,
            })
        }
    }
}

/// Takes the block of an earlier version out. `None` when there is none, `Preserve` when the user
/// edited it.
fn preflight_drop(
    root: &Path,
    disk_path: &Path,
    rel_path: &Path,
    expected_block: &str,
    force: bool,
    record: &Option<&mut Record>,
) -> Result<Option<Action>, String> {
    let Some(record) = record.as_deref() else {
        return Ok(None);
    };
    checked_relative_parents(root, rel_path)?;
    let Some(entry) = metadata_at(disk_path, rel_path)? else {
        return Ok(None);
    };
    if !entry.is_file() || is_link(&entry) {
        return Err(at(rel_path, "the destination must be a regular file"));
    }
    let previous = fs::read(disk_path).map_err(|err| at(rel_path, err))?;
    let text = std::str::from_utf8(&previous)
        .map_err(|_| at(rel_path, "the existing file is not valid UTF-8"))?;
    let Some((start, end)) = parse_managed_block(text).map_err(|err| at(rel_path, err))? else {
        return Ok(None);
    };
    if !force
        && !same_content(&text.as_bytes()[start..end], expected_block)
        && !record.owns(CLAUDE_BLOCK, &installed::block_digest(&text[start..end]))
    {
        return Ok(Some(Action::Preserve));
    }
    if entry.permissions().readonly() {
        return Err(at(rel_path, "the file is read-only"));
    }
    Ok(Some(
        match uninstall::without_block(text, start, end, CLAUDE_BLOCK, record) {
            Some(updated) => Action::Update { previous, updated },
            None => Action::Delete { previous },
        },
    ))
}

fn at(path: &Path, message: impl std::fmt::Display) -> String {
    format!("{}: {message}", path.display())
}

fn metadata_at(disk_path: &Path, rel_path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(disk_path) {
        Ok(entry) => Ok(Some(entry)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(at(rel_path, err)),
    }
}

fn metadata(path: &Path) -> Result<Option<Metadata>, String> {
    metadata_at(path, path)
}

pub(crate) fn is_link(entry: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    entry.file_type().is_symlink()
}

pub(crate) fn checked_parents(path: &Path) -> Result<(), String> {
    for parent in path
        .ancestors()
        .skip(1)
        .filter(|p| !p.as_os_str().is_empty())
    {
        if let Some(entry) = metadata(parent)?
            && (!entry.is_dir() || is_link(&entry))
        {
            return Err(at(parent, "the parent path must be a real directory"));
        }
    }
    Ok(())
}

pub(crate) fn checked_relative_parents(root: &Path, relative: &Path) -> Result<(), String> {
    let Some(rel_parent) = relative.parent() else {
        return Ok(());
    };
    let mut current = root.to_path_buf();
    let mut rel_display = std::path::PathBuf::new();
    for component in rel_parent.components() {
        current.push(component);
        rel_display.push(component);
        if let Some(entry) = metadata_at(&current, &rel_display)?
            && (!entry.is_dir() || is_link(&entry))
        {
            return Err(at(&rel_display, "the parent path must be a real directory"));
        }
    }
    Ok(())
}

fn preflight(
    root: &Path,
    disk_path: &Path,
    rel_path: &Path,
    output: &Output,
    force: bool,
    owned: &dyn Fn(&str) -> bool,
) -> Result<Action, String> {
    checked_relative_parents(root, rel_path)?;
    let Some(entry) = metadata_at(disk_path, rel_path)? else {
        return Ok(Action::Create);
    };
    if output.protected && (entry.is_file() || is_link(&entry)) {
        return Ok(Action::Preserve);
    }
    if !entry.is_file() || is_link(&entry) {
        return Err(at(rel_path, "the destination must be a regular file"));
    }
    let existing = fs::read(disk_path).map_err(|err| at(rel_path, err))?;
    let matches = same_content(&existing, &output.content);
    let hook_needs_repair = rel_path == Path::new(HOOK)
        && (existing != output.content.as_bytes() || !hook_mode_matches(&entry));
    if matches && !hook_needs_repair {
        return Ok(Action::Unchanged);
    }
    if !force && !matches && !owned(&installed::digest(&existing)) {
        return Err(at(
            rel_path,
            "the existing configuration differs. Use --force to replace it",
        ));
    }
    if entry.permissions().readonly() {
        return Err(at(rel_path, "the file is read-only"));
    }
    Ok(Action::Update {
        previous: existing,
        updated: output.content.clone(),
    })
}

pub(crate) fn same_content(existing: &[u8], expected: &str) -> bool {
    std::str::from_utf8(existing)
        .is_ok_and(|content| content.replace("\r\n", "\n") == expected.replace("\r\n", "\n"))
}

fn hook_mode_matches(_entry: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _entry.permissions().mode() & 0o777 == 0o755
    }
    #[cfg(not(unix))]
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_managed_block_without_overwriting_existing_user_content() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let agents_user = "# Custom AGENTS\nKeep this verbatim";
        let claude_user = "# Custom CLAUDE\r\nKeep CRLF verbatim\r\n";
        fs::write(root.join("AGENTS.md"), agents_user).unwrap();
        fs::write(root.join("CLAUDE.md"), claude_user).unwrap();

        let first = run_in(root, Target::All, None, false, false).unwrap();
        assert_eq!(first.updated, 2);

        let agents_after = fs::read_to_string(root.join("AGENTS.md")).unwrap();
        assert!(agents_after.starts_with(agents_user));
        assert!(agents_after.contains(BEGIN_MARKER));
        assert!(agents_after.contains(".agents/rules/workflow.md"));
        assert!(agents_after.contains(END_MARKER));

        let claude_after = fs::read_to_string(root.join("CLAUDE.md")).unwrap();
        assert!(claude_after.starts_with(claude_user));
        assert!(claude_after.contains("\r\n<!-- BEGIN hypercoop -->\r\n"));
        assert!(claude_after.contains(".claude/rules/workflow.md"));
        assert!(!claude_after.replace("\r\n", "").contains('\n'));

        let second = run_in(root, Target::All, None, false, false).unwrap();
        assert_eq!(second.created, 0);
        assert_eq!(second.updated, 0);

        let forced = run_in(root, Target::All, None, true, false).unwrap();
        assert_eq!(forced.updated, 0);
        assert_eq!(
            fs::read_to_string(root.join("AGENTS.md")).unwrap(),
            agents_after
        );
        assert_eq!(
            fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
            claude_after
        );
    }

    #[test]
    fn updates_only_managed_slice_with_force_and_preserves_surrounding_text_and_crlf() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let header = "# Top user notes\r\n\r\n";
        let footer = "\r\n# Bottom user notes\r\n";
        let initial = format!("{header}{BEGIN_MARKER}\r\nstale block\r\n{END_MARKER}\r\n{footer}");
        fs::write(root.join("AGENTS.md"), &initial).unwrap();

        let err = run_in(root, Target::Codex, None, false, false).unwrap_err();
        assert!(
            err.contains("AGENTS.md") && err.contains("--force"),
            "{err}"
        );
        assert_eq!(fs::read_to_string(root.join("AGENTS.md")).unwrap(), initial);
        assert!(!root.join(".agents").exists());

        let forced = run_in(root, Target::Codex, None, true, false).unwrap();
        assert_eq!(forced.updated, 1);

        let updated = fs::read_to_string(root.join("AGENTS.md")).unwrap();
        assert!(updated.starts_with(header), "{updated}");
        assert!(updated.ends_with(footer), "{updated}");
        assert!(!updated.contains("stale block"), "{updated}");
        assert!(updated.contains(".agents/skills/hypercoop-discovery/SKILL.md"));
        assert!(!updated.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn malformed_markers_abort_preflight_before_writing_anything() {
        let cases = [
            "user\n<!-- BEGIN hypercoop -->\nunclosed\n",
            "user\n<!-- END hypercoop -->\n",
            "<!-- END hypercoop -->\n<!-- BEGIN hypercoop -->\n",
            "<!-- BEGIN hypercoop -->\na\n<!-- END hypercoop -->\n<!-- BEGIN hypercoop -->\nb\n<!-- END hypercoop -->\n",
            "inline <!-- BEGIN hypercoop -->\nbody\n<!-- END hypercoop -->\n",
        ];

        for malformed in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            fs::write(root.join("CLAUDE.md"), malformed).unwrap();

            let err = run_in(root, Target::All, None, true, false).unwrap_err();
            assert!(err.contains("CLAUDE.md"), "{err}");
            assert_eq!(
                fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
                malformed
            );
            assert!(!root.join("AGENTS.md").exists());
            assert!(!root.join(".claude").exists());
            assert!(!root.join(".agents").exists());
            assert!(!root.join("docs").exists());
        }
    }

    #[test]
    fn global_init_writes_rules_skills_and_agents_only() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let first = run_global_in(home, Target::All, false).unwrap();
        assert!(first.created > 0);
        for path in [
            ".claude/CLAUDE.md",
            ".claude/rules/workflow.md",
            ".claude/skills/hypercoop-discovery/SKILL.md",
            ".claude/agents/worker.md",
            ".codex/AGENTS.md",
            ".codex/agents/worker.toml",
            ".agents/skills/hypercoop-discovery/SKILL.md",
        ] {
            assert!(home.join(path).is_file(), "{path}");
        }
        for name in [
            "hypercoop-grill-me",
            "hypercoop-teamwork",
            "hypercoop-swarm",
        ] {
            for dir in [".agents", ".claude"] {
                let path = home.join(format!("{dir}/skills/{name}/SKILL.md"));
                let skill = std::fs::read_to_string(path).unwrap();
                assert!(skill.contains(&format!("\nname: {name}\n")));
            }
        }
        assert!(!home.join("docs").exists());
        assert!(!home.join(".hypercoop").exists());
        assert!(!home.join("CLAUDE.md").exists());
        let second = run_global_in(home, Target::All, false).unwrap();
        assert_eq!((second.created, second.updated), (0, 0));
    }

    const SHIPPED: [&str; 3] = [
        include_str!("../tests/fixtures/discovery-shipped/v0.3.0.md"),
        include_str!("../tests/fixtures/discovery-shipped/v1.0.0.md"),
        include_str!("../tests/fixtures/discovery-shipped/v1.2.0.md"),
    ];
    const OLD: &str = ".claude/skills/discovery/SKILL.md";
    const NEW: &str = ".claude/skills/hypercoop-discovery/SKILL.md";

    fn put(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Runs init in project mode (`global` false) or global mode.
    fn install(root: &Path, global: bool, force: bool) -> Result<Summary, String> {
        if global {
            run_global_in(root, Target::Claude, force)
        } else {
            run_in(root, Target::Claude, None, force, false)
        }
    }

    #[test]
    fn clean_install_has_nothing_to_remove() {
        for global in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let summary = install(dir.path(), global, false).unwrap();
            assert!(dir.path().join(NEW).is_file());
            assert!(!dir.path().join(OLD).exists());
            assert_eq!((summary.removed, summary.leftover.len()), (0, 0));
        }
    }

    #[test]
    fn force_removes_every_shipped_version_and_its_empty_folder() {
        for global in [false, true] {
            for shipped in SHIPPED {
                for content in [shipped.to_owned(), shipped.replace('\n', "\r\n")] {
                    let dir = tempfile::tempdir().unwrap();
                    put(dir.path(), OLD, &content);
                    let summary = install(dir.path(), global, true).unwrap();
                    assert_eq!((summary.removed, summary.leftover.len()), (1, 0));
                    assert!(!dir.path().join(OLD).parent().unwrap().exists());
                    assert!(dir.path().join(NEW).is_file());
                }
            }
        }
    }

    #[test]
    fn other_files_keep_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), OLD, SHIPPED[2]);
        put(dir.path(), ".claude/skills/discovery/notes.md", "mine");
        assert_eq!(install(dir.path(), false, true).unwrap().removed, 1);
        assert!(!dir.path().join(OLD).exists());
        assert!(
            dir.path()
                .join(".claude/skills/discovery/notes.md")
                .is_file()
        );
    }

    #[test]
    fn leftover_is_reported_without_force_on_success_and_on_conflicts() {
        for global in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            put(dir.path(), OLD, SHIPPED[2]);
            let summary = install(dir.path(), global, false).unwrap();
            assert_eq!(summary.leftover, [OLD]);
            assert_eq!(summary.removed, 0);

            // A real upgrade: the managed rules differ from the new ones.
            put(dir.path(), ".claude/rules/workflow.md", "old rules\n");
            let err = install(dir.path(), global, false).unwrap_err();
            assert!(err.contains("--force") && err.contains(OLD), "{err}");
            assert_eq!(err.matches(OLD).count(), 1, "{err}");
            assert!(dir.path().join(OLD).is_file());
        }
    }

    #[test]
    fn notice_after_a_failed_removal_does_not_repeat_the_force_advice() {
        let paths = [OLD.to_owned()];
        assert!(leftover_notice(&paths, false).contains("--force"));
        assert!(!leftover_notice(&paths, true).contains("--force"));
    }

    #[test]
    fn edited_copies_and_user_skills_are_left_alone() {
        for global in [false, true] {
            for content in [
                format!("{}\nmine\n", SHIPPED[2]),
                "---\nname: discovery\n---\nMy own skill.\n".to_owned(),
            ] {
                let dir = tempfile::tempdir().unwrap();
                put(dir.path(), OLD, &content);
                for force in [false, true] {
                    let summary = install(dir.path(), global, force).unwrap();
                    assert_eq!((summary.removed, summary.leftover.len()), (0, 0));
                }
                assert_eq!(fs::read_to_string(dir.path().join(OLD)).unwrap(), content);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_and_linked_folders_are_left_alone() {
        use std::os::unix::fs::symlink;
        for global in [false, true] {
            for linked_folder in [false, true] {
                let outside = tempfile::tempdir().unwrap();
                let target = outside.path().join("SKILL.md");
                fs::write(&target, SHIPPED[2]).unwrap();
                let dir = tempfile::tempdir().unwrap();
                let old = dir.path().join(OLD);
                let folder = old.parent().unwrap();
                fs::create_dir_all(folder.parent().unwrap()).unwrap();
                if linked_folder {
                    symlink(outside.path(), folder).unwrap();
                } else {
                    fs::create_dir(folder).unwrap();
                    symlink(&target, &old).unwrap();
                }
                for force in [false, true] {
                    let summary = install(dir.path(), global, force).unwrap();
                    assert_eq!((summary.removed, summary.leftover.len()), (0, 0));
                }
                assert!(fs::symlink_metadata(&old).is_ok());
                assert_eq!(fs::read_to_string(&target).unwrap(), SHIPPED[2]);
            }
        }
    }
}
