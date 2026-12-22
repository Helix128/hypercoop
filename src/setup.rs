use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstObject, CstRootNode},
};
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value as TomlValue};

use crate::{emitters::Target, init, installed};

pub const CODEX: &str = ".codex/config.toml";
pub const CLAUDE_MCP: &str = ".mcp.json";
pub const CLAUDE_USER_MCP: &str = ".claude.json";
pub const CLAUDE_SETTINGS: &str = ".claude/settings.json";
pub const AGY_MCP: &str = ".gemini/config/mcp_config.json";
pub const AGY_SETTINGS: &str = ".gemini/settings.json";
pub const OPENCODE_SCHEMA: &str = "https://opencode.ai/config.json";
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
        if matches!(target, Target::Opencode) {
            plans.push(plan_opencode(root, options.global, options.force)?);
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
        if options.global
            && let Some(home) = global_home
        {
            let mut record = installed::load(home);
            let mut changed = false;
            for plan in plans.iter().filter(|plan| !plan.changes.keys.is_empty()) {
                record.note_setup(
                    &installed::relative(home, &plan.path),
                    plan.before.as_deref(),
                    &plan.after,
                    &plan.changes.keys,
                );
                changed = true;
            }
            if changed {
                installed::save(home, &record)?;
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

pub(crate) fn extract_codex_hc_block(
    path: &Path,
    source: &str,
) -> Result<(String, Option<String>), String> {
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

/// Puts the Hypercompact block back at the end of an edited Codex configuration.
pub(crate) fn append_block(source: &str, block: &str) -> String {
    let trimmed = source.trim_end_matches('\n');
    if trimmed.is_empty() {
        format!("{block}\n")
    } else {
        format!("{trimmed}\n\n{block}\n")
    }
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
        after = append_block(&after, &block);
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

pub fn opencode_config_path(dir: &Path) -> PathBuf {
    let json = dir.join("opencode.json");
    let jsonc = dir.join("opencode.jsonc");
    if fs::symlink_metadata(&jsonc).is_err() && fs::symlink_metadata(&json).is_ok() {
        json
    } else {
        jsonc
    }
}

pub fn parse_jsonc(path: &Path, source: Option<&str>) -> Result<Value, String> {
    let root = CstRootNode::parse(source.unwrap_or("{}"), &ParseOptions::default())
        .map_err(|error| at(path, error))?;
    match root.value() {
        None => Ok(json!({})),
        Some(node) if node.as_object().is_some() => {
            Ok(node.to_serde_value().unwrap_or_else(|| json!({})))
        }
        Some(_) => Err(at(path, "the JSON configuration must be an object")),
    }
}

fn command_basename(command: &str) -> &str {
    command.rsplit(['/', '\\']).next().unwrap_or(command)
}

pub fn opencode_entry_registered(entry: &Value) -> bool {
    let Some(command) = entry.get("command").and_then(Value::as_array) else {
        return false;
    };
    matches!(
        command
            .first()
            .and_then(Value::as_str)
            .map(command_basename),
        Some("hypercoop" | "hypercoop.exe")
    ) && command[1..] == [json!("mcp")]
        && entry.get("enabled").and_then(Value::as_bool) != Some(false)
        && entry.get("type").is_none_or(|kind| kind == "local")
}

pub fn opencode_registered(config: &Value) -> bool {
    let mcp = &config["mcp"];
    opencode_entry_registered(&mcp["servers"]["hypercoop"])
        || opencode_entry_registered(&mcp["hypercoop"])
}

fn opencode_entry() -> CstInputValue {
    CstInputValue::Object(vec![
        ("type".into(), "local".into()),
        (
            "command".into(),
            CstInputValue::Array(vec!["hypercoop".into(), "mcp".into()]),
        ),
    ])
}

fn nested(path: &[&str], leaf: CstInputValue) -> CstInputValue {
    path.iter().rev().fold(leaf, |value, key| {
        CstInputValue::Object(vec![((*key).into(), value)])
    })
}

fn plan_opencode(root: &Path, global: bool, force: bool) -> Result<Plan, String> {
    let (path, home) = if global {
        (
            opencode_config_path(&root.join(".config/opencode")),
            Some(root),
        )
    } else {
        (opencode_config_path(root), None)
    };
    let before = read_for_plan(&path)?;
    let text = before
        .clone()
        .unwrap_or_else(|| format!("{{\n  \"$schema\": \"{OPENCODE_SCHEMA}\"\n}}\n"));
    let cst = CstRootNode::parse(&text, &ParseOptions::default()).map_err(|err| at(&path, err))?;
    let object = match cst.value() {
        None => cst.object_value_or_set(),
        Some(node) => node
            .as_object()
            .ok_or_else(|| at(&path, "the JSON configuration must be an object"))?,
    };
    let mut changes = Changes::default();
    edit_opencode_mcp(&object, force, &mut changes);
    if let Some(home) = home {
        let rule = home.join(".agents/rules/workflow.md");
        edit_opencode_instructions(&object, &rule.display().to_string(), force, &mut changes);
    }
    let after = if changes.keys.is_empty() {
        text
    } else {
        keep_single_line(before.as_deref(), cst.to_string())
    };
    Ok(Plan {
        path,
        before,
        after,
        changes,
    })
}

fn edit_opencode_mcp(object: &CstObject, force: bool, changes: &mut Changes) {
    let Some(mcp_prop) = object.get("mcp") else {
        object.append("mcp", nested(&["servers", "hypercoop"], opencode_entry()));
        changes.keys.push("mcp.servers.hypercoop".into());
        return;
    };
    let Some(mcp) = mcp_prop.object_value() else {
        if force {
            mcp_prop.set_value(nested(&["servers", "hypercoop"], opencode_entry()));
            changes.keys.push("mcp.servers.hypercoop".into());
        } else {
            changes.notes.push("mcp".into());
        }
        return;
    };
    let value = mcp_prop
        .value()
        .and_then(|node| node.to_serde_value())
        .unwrap_or_else(|| json!({}));
    if opencode_registered(&json!({ "mcp": value })) {
        return;
    }
    let legacy = value.as_object().is_some_and(|entries| {
        entries.iter().any(|(key, entry)| {
            key != "servers"
                && key != "timeout"
                && entry.is_object()
                && (entry.get("type").is_some() || entry.get("command").is_some())
        })
    });
    let (target, key) = if legacy {
        (mcp, "mcp.hypercoop")
    } else {
        match mcp.get("servers") {
            None => {
                mcp.append("servers", nested(&["hypercoop"], opencode_entry()));
                changes.keys.push("mcp.servers.hypercoop".into());
                return;
            }
            Some(servers) => match servers.object_value() {
                Some(target) => (target, "mcp.servers.hypercoop"),
                None => {
                    if force {
                        servers.set_value(nested(&["hypercoop"], opencode_entry()));
                        changes.keys.push("mcp.servers.hypercoop".into());
                    } else {
                        changes.notes.push("mcp.servers".into());
                    }
                    return;
                }
            },
        }
    };
    match target.get("hypercoop") {
        None => {
            target.append("hypercoop", opencode_entry());
            changes.keys.push(key.into());
        }
        Some(existing) if force => {
            existing.set_value(opencode_entry());
            changes.keys.push(key.into());
        }
        Some(existing) => {
            let disabled = existing
                .value()
                .and_then(|node| node.to_serde_value())
                .is_some_and(|entry| {
                    entry.get("enabled").and_then(Value::as_bool) == Some(false)
                        && opencode_entry_registered(&{
                            let mut entry = entry.clone();
                            entry["enabled"] = json!(true);
                            entry
                        })
                });
            changes.notes.push(if disabled {
                format!("{key} (enabled: false)")
            } else {
                key.into()
            });
        }
    }
}

fn edit_opencode_instructions(object: &CstObject, rule: &str, force: bool, changes: &mut Changes) {
    let value = CstInputValue::Array(vec![rule.into()]);
    match object.get("instructions") {
        None => {
            object.append("instructions", value);
            changes.keys.push("instructions".into());
        }
        Some(prop) => match prop.array_value() {
            Some(list) => {
                let present = prop
                    .value()
                    .and_then(|node| node.to_serde_value())
                    .and_then(|items| items.as_array().cloned())
                    .is_some_and(|items| items.iter().any(|item| item == rule));
                if !present {
                    list.append(rule.into());
                    changes.keys.push("instructions".into());
                }
            }
            None if force => {
                prop.set_value(value);
                changes.keys.push("instructions".into());
            }
            None => changes.notes.push("instructions".into()),
        },
    }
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

/// Edits in place, so that key order, layout and line endings of the file survive.
fn plan_json(path: PathBuf, fields: &[(&str, Value)], force: bool) -> Result<Plan, String> {
    let before = read_for_plan(&path)?;
    // Strict JSON: these clients do not accept comments.
    parse_json(&path, before.as_deref())?;
    let text = before.clone().unwrap_or_else(|| "{}\n".into());
    let cst = CstRootNode::parse(&text, &ParseOptions::default()).map_err(|err| at(&path, err))?;
    let object = cst.object_value_or_set();
    let mut changes = Changes::default();
    for (key, value) in fields {
        set_json(&object, key, key, value, force, &mut changes);
    }
    let after = if changes.keys.is_empty() {
        text
    } else {
        keep_single_line(before.as_deref(), cst.to_string())
    };
    Ok(Plan {
        path,
        before,
        after,
        changes,
    })
}

/// Joins the lines that an insertion added to a file written on a single line.
pub(crate) fn keep_single_line(before: Option<&str>, after: String) -> String {
    let Some(before) = before else {
        return after;
    };
    let line = before.trim_end();
    if line.contains('\n') || line == "{}" || line.is_empty() {
        return after;
    }
    let mut joined: String = after.lines().map(str::trim_start).collect();
    joined.push_str(&before[line.len()..]);
    let value = |text: &str| parse_jsonc(Path::new(""), Some(text)).ok();
    // A trailing line comment would swallow what follows it.
    if value(&joined) == value(&after) {
        joined
    } else {
        after
    }
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(*value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(input).collect()),
        Value::Object(entries) => CstInputValue::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), input(value)))
                .collect(),
        ),
    }
}

fn set_json(
    object: &CstObject,
    key: &str,
    full_key: &str,
    value: &Value,
    force: bool,
    changes: &mut Changes,
) {
    if let Some((section, rest)) = key.split_once('.') {
        let child = match object.get(section) {
            None => object.object_value_or_set(section),
            Some(prop) => match prop.object_value() {
                Some(child) => child,
                None if force => {
                    prop.set_value(CstInputValue::Object(Vec::new()));
                    prop.object_value().unwrap()
                }
                None => {
                    changes.notes.push(full_key.into());
                    return;
                }
            },
        };
        set_json(&child, rest, full_key, value, force, changes);
        return;
    }
    let Some(prop) = object.get(key) else {
        object.append(key, input(value));
        changes.keys.push(full_key.into());
        return;
    };
    if key == CLAUDE_ENABLED
        && let Some(list) = prop.array_value()
    {
        let mut ours = list.elements().into_iter().filter(|node| {
            node.to_serde_value()
                .is_some_and(|item| item == "hypercoop")
        });
        if ours.next().is_none() {
            list.append("hypercoop".into());
            changes.keys.push(full_key.into());
        }
        for duplicate in ours {
            duplicate.remove();
            changes.keys.push(full_key.into());
        }
        changes.keys.dedup();
        return;
    }
    if prop
        .value()
        .and_then(|node| node.to_serde_value())
        .is_some_and(|existing| existing == *value)
    {
        return;
    }
    if !force {
        changes.notes.push(full_key.into());
        return;
    }
    prop.set_value(input(value));
    changes.keys.push(full_key.into());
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

    const OPENCODE_FIXTURE: &str = concat!(
        "{\r\n",
        "  // header comment\r\n",
        "  \"$schema\": \"https://opencode.ai/config.json\", /* inline */\r\n",
        "  \"model\": \"anthropic/claude-opus-5-5\",\r\n",
        "  \"mcp\": {\r\n",
        "    \"servers\": {\r\n",
        "      // skills index\r\n",
        "      \"hypercompact-skills\": {\r\n",
        "        \"type\": \"local\",\r\n",
        "        \"command\": [\"/usr/bin/hypercomp\", \"skills\", \"mcp\",],\r\n",
        "      },\r\n",
        "    },\r\n",
        "  },\r\n",
        "  \"zeta\": 1, // last\r\n",
        "}\r\n",
    );

    fn opencode_options(global: bool, dry_run: bool, force: bool) -> Options {
        Options {
            target: Some(Target::Opencode),
            global,
            dry_run,
            force,
            optimize: false,
        }
    }

    fn project_with(source: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.jsonc");
        fs::write(&path, source).unwrap();
        (dir, path)
    }

    #[test]
    fn opencode_inserts_entry_and_preserves_everything_else_with_crlf() {
        let (dir, path) = project_with(OPENCODE_FIXTURE);
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        assert!(!updated.replace("\r\n", "").contains('\n'), "{updated:?}");
        let parsed = parse_jsonc(&path, Some(&updated)).unwrap();
        assert_eq!(
            parsed["mcp"]["servers"]["hypercoop"],
            json!({"type": "local", "command": ["hypercoop", "mcp"]})
        );
        assert!(opencode_registered(&parsed));
        let inserted = concat!(
            "      \"hypercoop\": {\r\n",
            "        \"type\": \"local\",\r\n",
            "        \"command\": [\"hypercoop\", \"mcp\"],\r\n",
            "      },\r\n",
        );
        let anchor = "      },\r\n    },\r\n  },\r\n";
        let expected = OPENCODE_FIXTURE.replacen(
            anchor,
            &format!("      }},\r\n{inserted}    }},\r\n  }},\r\n"),
            1,
        );
        assert_eq!(updated, expected);

        let plan = plan_opencode(dir.path(), false, false).unwrap();
        assert!(plan.changes.keys.is_empty() && plan.changes.notes.is_empty());
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
    }

    #[test]
    fn opencode_creates_schema_file_and_prefers_existing_json() {
        let dir = tempfile::tempdir().unwrap();
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        let path = dir.path().join("opencode.jsonc");
        let parsed = parse_jsonc(&path, read(&path).unwrap().as_deref()).unwrap();
        assert_eq!(parsed["$schema"], OPENCODE_SCHEMA);
        assert!(opencode_registered(&parsed));
        assert!(!dir.path().join("opencode.json").exists());

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), "{\"model\": \"x\"}\n").unwrap();
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        assert!(!dir.path().join("opencode.jsonc").exists());
        let json = fs::read_to_string(dir.path().join("opencode.json")).unwrap();
        assert!(
            json.contains("\"model\": \"x\"") && json.contains("hypercoop"),
            "{json}"
        );
    }

    #[test]
    fn opencode_absolute_entry_counts_as_registered_and_disabled_is_reported() {
        let source = "{\n  \"mcp\": {\n    \"servers\": {\n      \"hypercoop\": {\"type\": \"local\", \"command\": [\"/home/u/.local/bin/hypercoop\", \"mcp\"]}\n    }\n  }\n}\n";
        let (dir, path) = project_with(source);
        let plan = plan_opencode(dir.path(), false, false).unwrap();
        assert!(plan.changes.keys.is_empty() && plan.changes.notes.is_empty());
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), source);

        for (source, note) in [
            (
                source.replace("\"command\"", "\"enabled\": false, \"command\""),
                "mcp.servers.hypercoop (enabled: false)",
            ),
            (
                source.replace("\"mcp\"]", "\"mcp\", \"--x\"]"),
                "mcp.servers.hypercoop",
            ),
        ] {
            fs::write(&path, &source).unwrap();
            let plan = plan_opencode(dir.path(), false, false).unwrap();
            assert_eq!(plan.changes.notes, [note]);
            assert!(plan.changes.keys.is_empty());
            run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
            run_in(dir.path(), None, opencode_options(false, false, true)).unwrap();
            let forced = fs::read_to_string(&path).unwrap();
            let parsed = parse_jsonc(&path, Some(&forced)).unwrap();
            assert_eq!(
                parsed["mcp"]["servers"]["hypercoop"],
                json!({"type": "local", "command": ["hypercoop", "mcp"]})
            );
        }
    }

    #[test]
    fn opencode_legacy_shape_writes_top_level_entry() {
        let source = "{\n  \"mcp\": {\n    // legacy\n    \"hypercompact-skills\": {\"type\": \"local\", \"command\": [\"hypercomp\"]},\n    \"timeout\": 5\n  }\n}\n";
        let (dir, path) = project_with(source);
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        let parsed = parse_jsonc(&path, Some(&updated)).unwrap();
        assert_eq!(
            parsed["mcp"]["hypercoop"],
            json!({"type": "local", "command": ["hypercoop", "mcp"]})
        );
        assert!(parsed["mcp"].get("servers").is_none());
        assert!(updated.contains("// legacy") && updated.contains("\"timeout\": 5"));
        assert!(opencode_registered(&parsed));

        // A servers-only object is not legacy.
        let (dir, path) = project_with("{\"mcp\": {\"servers\": {}, \"timeout\": 3}}");
        run_in(dir.path(), None, opencode_options(false, false, false)).unwrap();
        let parsed = parse_jsonc(&path, read(&path).unwrap().as_deref()).unwrap();
        assert!(opencode_entry_registered(
            &parsed["mcp"]["servers"]["hypercoop"]
        ));
        assert_eq!(parsed["mcp"]["timeout"], 3);
    }

    #[test]
    fn opencode_non_object_mcp_is_kept_unless_forced() {
        let (dir, path) = project_with("{\"mcp\": 5}");
        let plan = plan_opencode(dir.path(), false, false).unwrap();
        assert_eq!(plan.changes.notes, ["mcp"]);
        assert_eq!(plan.after, "{\"mcp\": 5}");
        run_in(dir.path(), None, opencode_options(false, false, true)).unwrap();
        let parsed = parse_jsonc(&path, read(&path).unwrap().as_deref()).unwrap();
        assert!(opencode_registered(&parsed));
    }

    #[test]
    fn opencode_global_adds_instructions_once() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".config/opencode/opencode.jsonc");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\n  \"instructions\": [\"a.md\"], // keep\n}\n").unwrap();
        let rule = home.path().join(".agents/rules/workflow.md");
        let rule = rule.display().to_string();
        for _ in 0..2 {
            run_in(
                root.path(),
                Some(home.path()),
                opencode_options(true, false, false),
            )
            .unwrap();
        }
        let updated = fs::read_to_string(&path).unwrap();
        let parsed = parse_jsonc(&path, Some(&updated)).unwrap();
        assert_eq!(parsed["instructions"], json!(["a.md", rule]));
        assert!(updated.contains("// keep"), "{updated}");
        assert!(opencode_registered(&parsed));
        assert!(!root.path().join("opencode.jsonc").exists());

        // Missing array is created; non-array is kept unless forced.
        fs::write(&path, "{\"instructions\": \"a.md\"}").unwrap();
        let plan = plan_opencode(home.path(), true, false).unwrap();
        assert_eq!(plan.changes.notes, ["instructions"]);
        assert!(plan.after.contains("\"instructions\": \"a.md\""));
        run_in(
            root.path(),
            Some(home.path()),
            opencode_options(true, false, true),
        )
        .unwrap();
        let parsed = parse_jsonc(&path, read(&path).unwrap().as_deref()).unwrap();
        assert_eq!(parsed["instructions"], json!([rule]));
    }

    #[test]
    fn opencode_global_prefers_existing_json_and_dry_run_writes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let json_path = home.path().join(".config/opencode/opencode.json");
        fs::create_dir_all(json_path.parent().unwrap()).unwrap();
        fs::write(&json_path, "{}\n").unwrap();
        run_in(
            root.path(),
            Some(home.path()),
            opencode_options(true, true, false),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&json_path).unwrap(), "{}\n");
        assert!(!home.path().join(".config/opencode/opencode.jsonc").exists());

        let fresh = tempfile::tempdir().unwrap();
        run_in(fresh.path(), None, opencode_options(false, true, false)).unwrap();
        assert_eq!(fs::read_dir(fresh.path()).unwrap().count(), 0);
        run_in(
            root.path(),
            Some(home.path()),
            opencode_options(true, false, false),
        )
        .unwrap();
        assert!(
            fs::read_to_string(&json_path)
                .unwrap()
                .contains("hypercoop")
        );
    }

    #[test]
    fn opencode_rejects_invalid_or_non_object_config_before_writing() {
        for source in ["{", "[1]"] {
            let (dir, path) = project_with(source);
            assert!(run_in(dir.path(), None, opencode_options(false, false, true)).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
        }
    }
}
