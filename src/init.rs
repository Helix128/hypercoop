use std::{
    fs::{self, Metadata},
    io::{self, Write},
    path::Path,
};

use hypercoop::{
    config::{self, Config, WorkflowMode},
    worktree,
};

use crate::emitters::{self, BEGIN_MARKER, END_MARKER, Output, Target};

const HOOK: &str = ".git/hooks/pre-commit";
const HOOK_CONTENT: &str = "#!/bin/sh\nexec hypercoop validate\n";

enum Action {
    Create,
    Unchanged,
    Update { previous: Vec<u8>, updated: String },
    Preserve,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub created: usize,
    pub unchanged: usize,
    pub updated: usize,
    pub preserved: usize,
}

pub fn run(
    target: Target,
    mode: Option<WorkflowMode>,
    force: bool,
    with_git_hook: bool,
) -> Result<(), String> {
    let summary = run_in(Path::new("."), target, mode, force, with_git_hook)?;
    println!(
        "created: {} | unchanged: {} | updated: {} | preserved: {}",
        summary.created, summary.unchanged, summary.updated, summary.preserved
    );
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

    apply(root, outputs, mode, force, true)
}

/// Writes rules, skills and agent profiles under `home` instead of a project.
pub(crate) fn run_global_in(home: &Path, target: Target, force: bool) -> Result<Summary, String> {
    apply(home, emitters::render_global(target)?, None, force, false)
}

pub fn run_global(target: Target, force: bool) -> Result<(), String> {
    let summary = run_global_in(&crate::setup::home()?, target, force)?;
    println!(
        "created: {} | unchanged: {} | updated: {} | preserved: {}",
        summary.created, summary.unchanged, summary.updated, summary.preserved
    );
    Ok(())
}

fn apply(
    root: &Path,
    outputs: emitters::Outputs,
    mode: Option<WorkflowMode>,
    force: bool,
    project: bool,
) -> Result<Summary, String> {
    let approval = root.join(".hypercoop/approval.toml");
    let mut summary = Summary {
        preserved: usize::from(project && fs::symlink_metadata(approval).is_ok()),
        ..Summary::default()
    };
    let mut writes = Vec::new();
    let mut conflicts = Vec::new();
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
        let action_result = if is_managed_block_path(rel_path) {
            preflight_managed(root, &disk_path, rel_path, &output.content, force)
        } else {
            preflight(root, &disk_path, rel_path, output, force)
        };
        match action_result {
            Ok(Action::Preserve) => summary.preserved += 1,
            Ok(Action::Unchanged) => summary.unchanged += 1,
            Ok(action) => writes.push((path_str.clone(), action)),
            Err(error) => conflicts.push(error),
        }
    }
    if !conflicts.is_empty() {
        return Err(conflicts.join("\n"));
    }

    let mut staged = Vec::new();
    for (path_str, action) in writes {
        let rel_path = Path::new(&path_str);
        let disk_path = root.join(rel_path);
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
        staged.push((path_str, action, temporary));
    }
    // shortcut: atomic publication per file, add a transaction journal if recovery across files is required.
    for (path_str, action, temporary) in staged {
        let rel_path = Path::new(&path_str);
        let disk_path = root.join(rel_path);
        checked_relative_parents(root, rel_path)?;
        match action {
            Action::Create => {
                temporary
                    .persist_noclobber(&disk_path)
                    .map_err(|err| at(rel_path, err))?;
                summary.created += 1;
            }
            Action::Update { previous, .. } => {
                if !metadata_at(&disk_path, rel_path)?
                    .is_some_and(|entry| entry.is_file() && !is_link(&entry))
                    || fs::read(&disk_path).map_err(|err| at(rel_path, err))? != previous
                {
                    return Err(at(rel_path, "changed since preflight"));
                }
                temporary
                    .persist(&disk_path)
                    .map_err(|err| at(rel_path, err))?;
                summary.updated += 1;
            }
            _ => unreachable!(),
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
            if !force {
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

fn checked_relative_parents(root: &Path, relative: &Path) -> Result<(), String> {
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
    if !force && !matches {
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
}
