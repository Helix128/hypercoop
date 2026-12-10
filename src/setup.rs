use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value as TomlValue};

use crate::{emitters::Target, init};

pub const CODEX: &str = ".codex/config.toml";
pub const CLAUDE_MCP: &str = ".mcp.json";
pub const CLAUDE_USER_MCP: &str = ".claude.json";
pub const CLAUDE_SETTINGS: &str = ".claude/settings.json";
pub const AGY_MCP: &str = ".gemini/config/mcp_config.json";
pub const AGY_SETTINGS: &str = ".gemini/settings.json";
pub const CLAUDE_DEPTH: &str = "CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH";
pub const CLAUDE_ENABLED: &str = "enabledMcpjsonServers";
const CODEX_HC_BEGIN: &str = "# BEGIN hypercompact-skills MCP";
const CODEX_HC_END: &str = "# END hypercompact-skills MCP";

pub struct Options {
    pub target: Option<Target>,
    pub global: bool,
    pub dry_run: bool,
    pub force: bool,
    pub optimize: bool,
}

#[derive(Default)]
struct Changes {
    keys: Vec<String>,
    notes: Vec<String>,
}

struct Plan {
    path: PathBuf,
    before: Option<String>,
    after: String,
    changes: Changes,
}

pub fn home() -> Result<PathBuf, String> {
    const HOME_KEY: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let path = env::var_os("HYPERCOOP_HOME")
        .or_else(|| env::var_os(HOME_KEY))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| format!("set HYPERCOOP_HOME or {HOME_KEY} to an absolute path"))?;
    Ok(path)
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

pub fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(source) => Ok(Some(source)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(at(path, error)),
    }
}

pub fn parse_toml(path: &Path, source: Option<&str>) -> Result<DocumentMut, String> {
    source
        .unwrap_or("")
        .parse()
        .map_err(|error| at(path, error))
}

pub fn parse_json(path: &Path, source: Option<&str>) -> Result<Value, String> {
    let value: Value =
        serde_json::from_str(source.unwrap_or("{}")).map_err(|error| at(path, error))?;
    if !value.is_object() {
        return Err(at(path, "the JSON configuration must be an object"));
    }
    Ok(value)
}

pub fn run(options: Options) -> Result<(), String> {
    let global_home = if options.global { Some(home()?) } else { None };
    run_in(Path::new("."), global_home.as_deref(), options)
}

pub(crate) fn run_in(
    project_root: &Path,
    global_home: Option<&Path>,
    options: Options,
) -> Result<(), String> {
    let mut plans = Vec::new();
    let mut notices = Vec::new();
    if let Some(target) = options.target {
        let root = if options.global {
            global_home.ok_or_else(|| {
                let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
                format!("set HYPERCOOP_HOME or {key} to an absolute path")
            })?
        } else {
            project_root
        };
        let all = matches!(target, Target::All);
        if all || matches!(target, Target::Codex) {
            plans.push(plan_codex(root.join(CODEX), options.force)?);
        }
        if all || matches!(target, Target::Claude) {
            if options.global {
                plans.push(plan_mcp(root.join(CLAUDE_USER_MCP), options.force)?);
            } else {
                plans.push(plan_mcp(root.join(CLAUDE_MCP), options.force)?);
            }
            plans.push(plan_claude(
                root.join(CLAUDE_SETTINGS),
                options.global,
                options.force,
            )?);
        }
        if all || matches!(target, Target::Agy) {
            if options.global {
                plans.push(plan_mcp(root.join(AGY_MCP), options.force)?);
            } else {
                notices.push(
                    "AGY: use --global to register hypercoop in ~/.gemini/config/mcp_config.json.",
                );
            }
        }
    }

    // Complete parsing and path checks for all selected files before touching disk.
    if !options.dry_run {
        let mut staged = Vec::new();
        for plan in plans.iter().filter(|plan| !plan.changes.keys.is_empty()) {
            let parent = plan.path.parent().unwrap();
            init::checked_parents(&plan.path)?;
            fs::create_dir_all(parent).map_err(|err| at(parent, err))?;
            let mut temp =
                tempfile::NamedTempFile::new_in(parent).map_err(|err| at(&plan.path, err))?;
            temp.write_all(plan.after.as_bytes())
                .map_err(|err| at(&plan.path, err))?;
            if let Some(entry) = fs::symlink_metadata(&plan.path)
                .ok()
                .filter(|entry| entry.is_file() && !init::is_link(entry))
            {
                temp.as_file()
                    .set_permissions(entry.permissions())
                    .map_err(|err| at(&plan.path, err))?;
            }
            staged.push((plan, temp));
        }
        for (plan, temp) in staged {
            init::checked_parents(&plan.path)?;
            if read_for_plan(&plan.path)? != plan.before {
                return Err(at(&plan.path, "changed since preflight"));
            }
            if plan.before.is_some() {
                temp.persist(&plan.path)
                    .map_err(|err| at(&plan.path, err))?;
            } else {
                temp.persist_noclobber(&plan.path)
                    .map_err(|err| at(&plan.path, err))?;
            }
        }
    }

    for notice in notices {
        println!("{notice}");
    }
    for plan in plans {
        let action = match (
            plan.changes.keys.is_empty(),
            options.dry_run,
            plan.before.is_some(),
        ) {
            (true, _, _) => "unchanged",
            (false, true, true) => "would update",
            (false, true, false) => "would create",
            (false, false, true) => "updated",
            (false, false, false) => "created",
        };
        println!("{}: {action}", plan.path.display());
        for key in plan.changes.keys {
            println!("  {key}");
        }
        for note in plan.changes.notes {
            println!("  {note} (existing value preserved)");
        }
    }
    if options.optimize {
        crate::optimize::run_optimize(project_root, options.dry_run, options.force);
    }
    Ok(())
}

fn read_for_plan(path: &Path) -> Result<Option<String>, String> {
    init::checked_parents(path)?;
    match fs::symlink_metadata(path) {
        Ok(entry) if !entry.is_file() || init::is_link(&entry) => {
            Err(at(path, "the configuration must be a regular file"))
        }
        Ok(_) => read(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(at(path, error)),
    }
}

fn extract_codex_hc_block(path: &Path, source: &str) -> Result<(String, Option<String>), String> {
    let normalized = source.replace("\r\n", "\n");
    let has_trailing_nl = normalized.ends_with('\n');
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let content_lines = if has_trailing_nl {
        &raw_lines[..raw_lines.len() - 1]
    } else {
        &raw_lines[..]
    };

    let begin_lines: Vec<usize> = content_lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| (line.trim() == CODEX_HC_BEGIN).then_some(idx))
        .collect();
    let end_lines: Vec<usize> = content_lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| (line.trim() == CODEX_HC_END).then_some(idx))
        .collect();
    let begin_matches = normalized.match_indices(CODEX_HC_BEGIN).count();
    let end_matches = normalized.match_indices(CODEX_HC_END).count();

    if begin_lines.is_empty() && end_lines.is_empty() && begin_matches == 0 && end_matches == 0 {
        return Ok((normalized, None));
    }
    if begin_lines.len() != 1 || end_lines.len() != 1 || begin_matches != 1 || end_matches != 1 {
        return Err(at(
            path,
            "malformed # BEGIN/END hypercompact-skills MCP markers in .codex/config.toml",
        ));
    }
    let b = begin_lines[0];
    let e = end_lines[0];
    if b >= e {
        return Err(at(
            path,
            "malformed # BEGIN/END hypercompact-skills MCP markers (END precedes BEGIN) in .codex/config.toml",
        ));
    }

    let block = content_lines[b..=e].join("\n");
    let mut remaining_lines = Vec::with_capacity(content_lines.len());
    remaining_lines.extend_from_slice(&content_lines[..b]);
    remaining_lines.extend_from_slice(&content_lines[e + 1..]);
    let mut remaining = remaining_lines.join("\n");
    if !remaining.is_empty() && has_trailing_nl {
        remaining.push('\n');
    }
    Ok((remaining, Some(block)))
}

fn plan_codex(path: PathBuf, force: bool) -> Result<Plan, String> {
    let before = read_for_plan(&path)?;
    let (toml_source, hc_block) = match before.as_deref() {
        Some(source) => {
            let (without_block, block) = extract_codex_hc_block(&path, source)?;
            (Some(without_block), block)
        }
        None => (None, None),
    };
    let mut doc = parse_toml(&path, toml_source.as_deref())?;
    let mut changes = Changes::default();
    let mut args = Array::new();
    args.push("mcp");
    for (key, value) in [
        ("agents.max_threads", 6.into()),
        ("agents.max_depth", 1.into()),
        ("mcp_servers.hypercoop.command", "hypercoop".into()),
        ("mcp_servers.hypercoop.args", TomlValue::Array(args)),
    ] {
        set_toml(doc.as_table_mut(), key, key, value, force, &mut changes);
    }
    let mut after = doc.to_string();
    if let Some(block) = hc_block {
        let trimmed = after.trim_end_matches('\n');
        after = if trimmed.is_empty() {
            format!("{block}\n")
        } else {
            format!("{trimmed}\n\n{block}\n")
        };
    }
    if before
        .as_ref()
        .is_some_and(|source| source.contains("\r\n"))
    {
        after = after.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(Plan {
        path,
        before,
        after,
        changes,
    })
}

fn set_toml(
    table: &mut dyn TableLike,
    key: &str,
    full_key: &str,
    mut value: TomlValue,
    force: bool,
    changes: &mut Changes,
) {
    if let Some((section, rest)) = key.split_once('.') {
        if table.get(section).is_some_and(|item| !item.is_table_like()) && !force {
            changes.notes.push(full_key.into());
            return;
        }
        if !table.get(section).is_some_and(Item::is_table_like) {
            let mut child = Table::new();
            child.set_implicit(true);
            table.insert(section, Item::Table(child));
        }
        set_toml(
            table.get_mut(section).unwrap().as_table_like_mut().unwrap(),
            rest,
            full_key,
            value,
            force,
            changes,
        );
    } else {
        if let Some(existing) = table.get_mut(key) {
            if existing
                .as_value()
                .is_some_and(|existing| equivalent_toml(existing, &value))
            {
                return;
            }
            if !force {
                changes.notes.push(full_key.into());
                return;
            }
            if let Some(existing) = existing.as_value() {
                *value.decor_mut() = existing.decor().clone();
            }
            *existing = Item::Value(value);
        } else {
            table.insert(key, Item::Value(value));
        }
        changes.keys.push(full_key.into());
    }
}

fn equivalent_toml(left: &TomlValue, right: &TomlValue) -> bool {
    match right {
        TomlValue::String(value) => left.as_str() == Some(value.value()),
        TomlValue::Integer(value) => left.as_integer() == Some(*value.value()),
        TomlValue::Array(right) => left.as_array().is_some_and(|left| {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| equivalent_toml(left, right))
        }),
        _ => false,
    }
}

fn plan_mcp(path: PathBuf, force: bool) -> Result<Plan, String> {
    plan_json(
        path,
        &[
            ("mcpServers.hypercoop.command", json!("hypercoop")),
            ("mcpServers.hypercoop.args", json!(["mcp"])),
        ],
        force,
    )
}

fn plan_claude(path: PathBuf, global: bool, force: bool) -> Result<Plan, String> {
    let depth = (
        concat!("env.", "CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH"),
        json!("3"),
    );
    if global {
        plan_json(path, &[depth], force)
    } else {
        plan_json(
            path,
            &[depth, (CLAUDE_ENABLED, json!(["hypercoop"]))],
            force,
        )
    }
}

fn plan_json(path: PathBuf, fields: &[(&str, Value)], force: bool) -> Result<Plan, String> {
    let before = read_for_plan(&path)?;
    let mut json = parse_json(&path, before.as_deref())?;
    let mut changes = Changes::default();
    for (key, value) in fields {
        set_json(&mut json, key, key, value, force, &mut changes);
    }
    let after = format!(
        "{}\n",
        serde_json::to_string_pretty(&json).map_err(|err| at(&path, err))?
    );
    Ok(Plan {
        path,
        before,
        after,
        changes,
    })
}

fn set_json(
    object: &mut Value,
    key: &str,
    full_key: &str,
    value: &Value,
    force: bool,
    changes: &mut Changes,
) {
    let object = object.as_object_mut().unwrap();
    if let Some((section, rest)) = key.split_once('.') {
        let child = object.entry(section).or_insert_with(|| json!({}));
        if !child.is_object() {
            if !force {
                changes.notes.push(full_key.into());
                return;
            }
            *child = json!({});
        }
        set_json(child, rest, full_key, value, force, changes);
    } else {
        if let Some(existing) = object.get_mut(key) {
            if key == CLAUDE_ENABLED
                && let Some(list) = existing.as_array_mut()
            {
                let mut found = false;
                let previous = list.len();
                list.retain(|item| item != "hypercoop" || !std::mem::replace(&mut found, true));
                if !found {
                    list.push(json!("hypercoop"));
                }
                if list.len() != previous {
                    changes.keys.push(full_key.into());
                }
                return;
            }
            if existing == value {
                return;
            }
            if !force {
                changes.notes.push(full_key.into());
                return;
            }
        }
        object.insert(key.into(), value.clone());
        changes.keys.push(full_key.into());
    }
}

pub fn toml_at<'a>(doc: &'a DocumentMut, path: &[&str]) -> Option<&'a Item> {
    let mut item = doc.as_item();
    for key in path {
        item = item.as_table_like()?.get(key)?;
    }
    Some(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_preserves_hypercompact_skills_mcp_block_and_crlf() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let codex_path = root.join(CODEX);
        fs::create_dir_all(codex_path.parent().unwrap()).unwrap();

        let hc_block = "\
# BEGIN hypercompact-skills MCP
[mcp_servers.hypercompact-skills]
command = \"/usr/local/bin/hypercomp\"
args = [\"skills\", \"mcp\"]
# END hypercompact-skills MCP";

        let initial = format!(
            "model = \"gpt-5\"\r\n\r\n{}\r\n\r\n[agents]\r\nmax_threads = 6\r\n",
            hc_block.replace('\n', "\r\n")
        );
        fs::write(&codex_path, initial).unwrap();

        run_in(
            root,
            None,
            Options {
                target: Some(Target::Codex),
                global: false,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();

        let updated = fs::read_to_string(&codex_path).unwrap();
        assert!(!updated.replace("\r\n", "").contains('\n'));
        let expected_crlf_block = hc_block.replace('\n', "\r\n");
        assert!(
            updated.ends_with(&format!("{expected_crlf_block}\r\n")),
            "{updated}"
        );
        let parsed: toml::Value = toml::from_str(&updated).unwrap();
        assert_eq!(parsed["model"].as_str(), Some("gpt-5"));
        assert_eq!(parsed["agents"]["max_depth"].as_integer(), Some(1));
        assert_eq!(
            parsed["mcp_servers"]["hypercoop"]["command"].as_str(),
            Some("hypercoop")
        );
        assert_eq!(
            parsed["mcp_servers"]["hypercompact-skills"]["command"].as_str(),
            Some("/usr/local/bin/hypercomp")
        );

        // Second run is idempotent.
        run_in(
            root,
            None,
            Options {
                target: Some(Target::Codex),
                global: false,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&codex_path).unwrap(), updated);

        // Forced update keeps hypercompact-skills block verbatim.
        let drifted = updated.replace("max_threads = 6", "max_threads = 2");
        fs::write(&codex_path, drifted).unwrap();
        run_in(
            root,
            None,
            Options {
                target: Some(Target::Codex),
                global: false,
                dry_run: false,
                force: true,
                optimize: false,
            },
        )
        .unwrap();
        let forced = fs::read_to_string(&codex_path).unwrap();
        assert!(forced.contains("max_threads = 6"), "{forced}");
        assert!(
            forced.ends_with(&format!("{expected_crlf_block}\r\n")),
            "{forced}"
        );
    }

    #[test]
    fn codex_malformed_hypercompact_markers_abort_before_any_writes() {
        let cases = [
            "# BEGIN hypercompact-skills MCP\n[mcp_servers.hypercompact-skills]\n",
            "# END hypercompact-skills MCP\n",
            "# END hypercompact-skills MCP\n# BEGIN hypercompact-skills MCP\n",
            "# BEGIN hypercompact-skills MCP\n# END hypercompact-skills MCP\n# BEGIN hypercompact-skills MCP\n# END hypercompact-skills MCP\n",
        ];

        for malformed in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let codex_path = root.join(CODEX);
            fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
            fs::write(&codex_path, malformed).unwrap();

            let err = run_in(
                root,
                None,
                Options {
                    target: Some(Target::All),
                    global: false,
                    dry_run: false,
                    force: true,
                    optimize: false,
                },
            )
            .unwrap_err();
            assert!(err.contains(".codex/config.toml"), "{err}");
            assert_eq!(fs::read_to_string(&codex_path).unwrap(), malformed);
            assert!(!root.join(CLAUDE_MCP).exists());
            assert!(!root.join(CLAUDE_SETTINGS).exists());
        }
    }

    #[test]
    fn claude_preserves_hypercompact_skills_and_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".claude")).unwrap();

        fs::write(
            root.join(CLAUDE_MCP),
            r#"{"mcpServers":{"hypercompact-skills":{"type":"stdio","command":"hypercomp","args":["skills","mcp"]}}}"#,
        )
        .unwrap();
        fs::write(
            root.join(CLAUDE_SETTINGS),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"hypercomp handle claude"}]}],"PostToolUse":[{"matcher":"*","hooks":[]}],"SessionStart":[{"hooks":[]}]},"customKey":"keep"}"#,
        )
        .unwrap();

        run_in(
            root,
            None,
            Options {
                target: Some(Target::Claude),
                global: false,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();

        let mcp: Value =
            serde_json::from_str(&fs::read_to_string(root.join(CLAUDE_MCP)).unwrap()).unwrap();
        assert_eq!(
            mcp["mcpServers"]["hypercompact-skills"]["command"],
            "hypercomp"
        );
        assert_eq!(mcp["mcpServers"]["hypercoop"]["command"], "hypercoop");

        let settings: Value =
            serde_json::from_str(&fs::read_to_string(root.join(CLAUDE_SETTINGS)).unwrap()).unwrap();
        assert_eq!(settings["customKey"], "keep");
        assert!(settings["hooks"]["PreToolUse"].is_array());
        assert!(settings["hooks"]["PostToolUse"].is_array());
        assert!(settings["hooks"]["SessionStart"].is_array());
        assert_eq!(settings["env"][CLAUDE_DEPTH], "3");
        assert_eq!(settings[CLAUDE_ENABLED], json!(["hypercoop"]));
    }

    #[test]
    fn agy_global_coexists_with_hypercompact_plugins() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();

        fs::create_dir_all(root.path().join(".agents/plugins/hypercompact")).unwrap();
        fs::create_dir_all(home.path().join(".gemini/config/plugins/hypercompact")).unwrap();
        fs::write(
            home.path().join(AGY_MCP),
            r#"{"mcpServers":{"hypercompact-skills":{"type":"stdio","command":"hypercomp","args":["skills","mcp"]}}}"#,
        )
        .unwrap();

        run_in(
            root.path(),
            Some(home.path()),
            Options {
                target: Some(Target::Agy),
                global: true,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();

        let mcp: Value =
            serde_json::from_str(&fs::read_to_string(home.path().join(AGY_MCP)).unwrap()).unwrap();
        assert_eq!(
            mcp["mcpServers"]["hypercompact-skills"]["command"],
            "hypercomp"
        );
        assert_eq!(mcp["mcpServers"]["hypercoop"]["command"], "hypercoop");
        assert!(root.path().join(".agents/plugins/hypercompact").is_dir());
        assert!(
            home.path()
                .join(".gemini/config/plugins/hypercompact")
                .is_dir()
        );
    }

    #[test]
    fn claude_global_registers_user_scope_mcp() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        run_in(
            root.path(),
            Some(home.path()),
            Options {
                target: Some(Target::Claude),
                global: true,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();
        let mcp: Value =
            serde_json::from_str(&fs::read_to_string(home.path().join(CLAUDE_USER_MCP)).unwrap())
                .unwrap();
        assert_eq!(mcp["mcpServers"]["hypercoop"]["command"], "hypercoop");
        assert!(!root.path().join(CLAUDE_MCP).exists());
    }
}
