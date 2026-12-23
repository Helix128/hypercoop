use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstRootNode},
};
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Value as TomlValue};

use crate::{
    edit,
    emitters::Target,
    init, installed,
    plugin::{self, Listed},
};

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
    /// `None` deletes the file.
    after: Option<String>,
    changes: Changes,
    /// The list entry that is ours.
    item: Option<String>,
}

impl Plan {
    fn new(path: PathBuf, before: Option<String>, after: String, changes: Changes) -> Self {
        // A file with nothing to change keeps what it has.
        let after = if changes.keys.is_empty() {
            before.clone()
        } else {
            Some(after)
        };
        Plan {
            path,
            before,
            after,
            changes,
            item: None,
        }
    }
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

pub fn run(options: Options, in_settings: bool) -> Result<(), String> {
    let global_home = if options.global { Some(home()?) } else { None };
    let claude = Claude {
        in_settings,
        probe: &plugin::probe,
    };
    run_with(Path::new("."), global_home.as_deref(), options, &claude)
}

/// How Claude Code is asked for its plugins, and whether the user wants the entry in any case.
struct Claude<'a> {
    in_settings: bool,
    probe: &'a dyn Fn() -> Listed,
}

#[cfg(test)]
pub(crate) fn run_in(
    project_root: &Path,
    global_home: Option<&Path>,
    options: Options,
) -> Result<(), String> {
    let claude = Claude {
        in_settings: true,
        probe: &|| Listed::Unknown,
    };
    run_with(project_root, global_home, options, &claude)
}

fn run_with(
    project_root: &Path,
    global_home: Option<&Path>,
    options: Options,
    claude: &Claude,
) -> Result<(), String> {
    let mut plans = Vec::new();
    let mut notices = Vec::new();
    // Claude Code's user-wide registration, settled after the other files.
    let mut server = None;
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
            plans.push(plan_codex(root.join(CODEX), options.global, options.force)?);
        }
        if all || matches!(target, Target::Claude) {
            if options.global {
                server = Some(Server::read(root, claude)?);
            } else {
                plans.push(plan_mcp(root.join(CLAUDE_MCP), false, options.force)?);
            }
            let settings = root.join(CLAUDE_SETTINGS);
            let closed = options.global.then(|| plugin::settings_closed(root));
            if let Some(reason) = closed.flatten() {
                notices.push(format!(
                    "{}: the sub-agent depth is not added, because {reason}.",
                    settings.display()
                ));
            } else {
                plans.push(plan_claude(settings, options.global, options.force)?);
            }
        }
        if all || matches!(target, Target::Agy) {
            if options.global {
                plans.push(plan_mcp(root.join(AGY_MCP), true, options.force)?);
            } else {
                notices.push(
                    "AGY: use --global to register hypercoop in ~/.gemini/config/mcp_config.json."
                        .to_owned(),
                );
            }
        }
        if matches!(target, Target::Opencode) {
            plans.push(plan_opencode(root, options.global, options.force)?);
        }
    }

    // Complete parsing, comparison and path checks for all selected files before touching disk.
    let global = global_home.filter(|_| options.global);
    verify(project_root, global, &plans)?;
    if let (Some(server), Some(home)) = (&server, global)
        && let Some(reason) = server.closed.as_ref().filter(|_| server.entry_only)
        && !server.own
        && !claude.in_settings
    {
        notices.push(format!(
            "Claude Code: {} registers Hypercoop, because {reason}.",
            home.join(CLAUDE_USER_MCP).display()
        ));
    }
    // Also for a dry run, which has to end as the real one.
    if let (Some(server), Some(home)) = (&mut server, global) {
        server.ask_if_closed(home, claude)?;
    }
    if !options.dry_run {
        write(global, &plans)?;
    }
    if let (Some(server), Some(home)) = (server, global) {
        if options.dry_run && !server.entry_only {
            notices.push(format!(
                "Claude Code: whether {} or {} registers Hypercoop is decided on the real run.",
                home.join(plugin::DIR).display(),
                home.join(CLAUDE_USER_MCP).display()
            ));
        } else if options.dry_run {
            plans.push(plan_mcp(home.join(CLAUDE_USER_MCP), true, options.force)?);
        } else {
            plans.extend(server.settle(home, claude, options.force, &mut notices)?);
        }
    }

    for plan in plans {
        let action = match (
            plan.changes.keys.is_empty(),
            options.dry_run,
            plan.before.is_some(),
            plan.after.is_some(),
        ) {
            (true, ..) => "unchanged",
            (false, true, _, false) => "would delete",
            (false, false, _, false) => "deleted",
            (false, true, true, _) => "would update",
            (false, true, false, _) => "would create",
            (false, false, true, _) => "updated",
            (false, false, false, _) => "created",
        };
        println!("{}: {action}", plan.path.display());
        for key in plan.changes.keys {
            println!("  {key}");
        }
        for note in plan.changes.notes {
            println!("  {note} (existing value preserved)");
        }
    }
    for notice in notices {
        println!("{notice}");
    }
    if options.optimize {
        crate::optimize::run_optimize(project_root, options.dry_run, options.force);
    }
    Ok(())
}

/// Fails for a change that would touch more than our own entries of a file that exists.
fn verify(project_root: &Path, global: Option<&Path>, plans: &[Plan]) -> Result<(), String> {
    for plan in plans.iter().filter(|plan| !plan.changes.keys.is_empty()) {
        let (Some(before), Some(after)) = (&plan.before, &plan.after) else {
            continue;
        };
        let relative = installed::relative(global.unwrap_or(project_root), &plan.path);
        edit::check(
            &relative,
            before,
            after,
            &plan.changes.keys,
            plan.item.as_deref(),
        )
        .map_err(|error| at(&plan.path, error))?;
    }
    Ok(())
}

/// Stages every file, then replaces each one that is still as it was read, and records it.
fn write(global: Option<&Path>, plans: &[Plan]) -> Result<(), String> {
    let mut staged = Vec::new();
    for plan in plans.iter().filter(|plan| !plan.changes.keys.is_empty()) {
        init::checked_parents(&plan.path)?;
        let Some(after) = &plan.after else {
            staged.push((plan, None));
            continue;
        };
        let parent = plan.path.parent().unwrap();
        fs::create_dir_all(parent).map_err(|err| at(parent, err))?;
        let mut temp =
            tempfile::NamedTempFile::new_in(parent).map_err(|err| at(&plan.path, err))?;
        temp.write_all(after.as_bytes())
            .map_err(|err| at(&plan.path, err))?;
        if let Some(entry) = fs::symlink_metadata(&plan.path)
            .ok()
            .filter(|entry| entry.is_file() && !init::is_link(entry))
        {
            temp.as_file()
                .set_permissions(entry.permissions())
                .map_err(|err| at(&plan.path, err))?;
        }
        staged.push((plan, Some(temp)));
    }
    for (plan, temp) in staged {
        init::checked_parents(&plan.path)?;
        if read_for_plan(&plan.path)? != plan.before {
            return Err(at(&plan.path, "changed since preflight"));
        }
        if let Some(home) = global {
            installed::keep_copy(home, &installed::relative(home, &plan.path))?;
        }
        match temp {
            Some(temp) if plan.before.is_some() => {
                temp.persist(&plan.path)
                    .map_err(|err| at(&plan.path, err))?;
            }
            Some(temp) => {
                temp.persist_noclobber(&plan.path)
                    .map_err(|err| at(&plan.path, err))?;
            }
            None => fs::remove_file(&plan.path).map_err(|err| at(&plan.path, err))?,
        }
    }
    let Some(home) = global else {
        return Ok(());
    };
    let known = installed::load(home);
    let mut record = known.clone();
    // Also of a file without a change: whose entry stands there is only known now.
    for plan in plans {
        let relative = installed::relative(home, &plan.path);
        match &plan.after {
            // Only the move to the plugin folder takes a registration out.
            Some(after)
                if relative != CLAUDE_USER_MCP
                    || installed::config_value(&relative, after)
                        .is_some_and(|value| installed::lookup(&value, REGISTRATION).is_some()) =>
            {
                record.note_setup(&relative, plan.before.as_deref(), after, &plan.changes.keys);
            }
            _ if plan.changes.keys.is_empty() => {}
            _ => {
                record.settings.remove(&relative);
            }
        }
    }
    if record != known {
        installed::save(home, &record)?;
    }
    Ok(())
}

const REGISTRATION: &str = "mcpServers.hypercoop";

/// What `.claude.json` holds before Claude Code's registration is settled.
struct Server {
    /// An entry of the user's stays, also with `--force`, and then it is the registration.
    own: bool,
    /// No folder is made: `--in-settings`, the user's own entry, or no place for the folder.
    entry_only: bool,
    /// Why nothing can be changed where the folder goes.
    closed: Option<String>,
    /// What `claude` said, when it had to be asked before the first change.
    listed: Option<Listed>,
}

impl Server {
    fn read(home: &Path, claude: &Claude) -> Result<Self, String> {
        let path = home.join(CLAUDE_USER_MCP);
        let value = parse_json(&path, read_for_plan(&path)?.as_deref())?;
        let record = installed::load(home);
        let own = installed::lookup(&value, REGISTRATION).is_some_and(|entry| {
            record.users(CLAUDE_USER_MCP, REGISTRATION, entry).is_some()
                || !installed::released(CLAUDE_USER_MCP, entry)
        });
        let mut entry_only = own || claude.in_settings;
        let closed = plugin::folder_closed(home);
        if let Some(reason) = &closed {
            let settled = plugin::settled(home, reason)?;
            if settled && entry_only {
                return Err(two_registrations(home, reason));
            }
            entry_only = !settled;
        // Also with the entry alone, a folder of that name takes part: it must be ours.
        } else if !entry_only || fs::symlink_metadata(home.join(plugin::DIR)).is_ok() {
            plugin::refuse_foreign(home)?;
        }
        Ok(Self {
            own,
            entry_only,
            closed,
            listed: None,
        })
    }

    /// A folder that cannot be taken out again must be the registration, or nothing is changed.
    fn ask_if_closed(&mut self, home: &Path, claude: &Claude) -> Result<(), String> {
        if let Some(reason) = self.closed.as_ref().filter(|_| !self.entry_only) {
            let listed = (claude.probe)();
            if listed == Listed::No {
                return Err(two_registrations(home, reason));
            }
            self.listed = Some(listed);
        }
        Ok(())
    }

    /// The plugin folder where Claude Code lists it, otherwise the entry in `.claude.json`, and never
    /// both. The file is read only now, since `claude` may write to it.
    fn settle(
        self,
        home: &Path,
        claude: &Claude,
        force: bool,
        notices: &mut Vec<String>,
    ) -> Result<Vec<Plan>, String> {
        let user = home.join(CLAUDE_USER_MCP);
        let mut keep = false;
        let was = plugin::in_place(home);
        if !self.entry_only {
            let (written, edited) = plugin::write(home, force)?;
            let listed = self.listed.unwrap_or_else(|| (claude.probe)());
            keep = match listed {
                Listed::Yes { .. } => true,
                Listed::No => false,
                Listed::Unknown => was,
            };
            if keep {
                for path in written {
                    notices.push(format!("{}: written", path.display()));
                }
                for path in edited {
                    notices.push(format!("{}: unchanged, you edited it", path.display()));
                }
                if listed == (Listed::Yes { enabled: false }) {
                    notices.push(format!(
                        "Claude Code: the plugin {} is disabled and stays disabled.",
                        plugin::ID
                    ));
                }
            }
        }
        if !keep {
            let (removed, edited) = plugin::remove(home, force)?;
            if was {
                for path in removed {
                    notices.push(format!("{}: deleted", path.display()));
                }
            }
            for path in &edited {
                notices.push(format!("{}: kept, you edited it", path.display()));
            }
            // An edited plugin.json still makes the folder a plugin.
            if edited.iter().any(|path| path.ends_with("plugin.json")) {
                notices.push(format!(
                    "Claude Code: no entry in {}, it would register Hypercoop twice.",
                    user.display()
                ));
                return Ok(Vec::new());
            }
            let mut plan = plan_mcp(user, true, force)?;
            if self.own && plan.changes.keys.is_empty() && plan.changes.notes.is_empty() {
                plan.changes.notes.push(REGISTRATION.into());
            }
            let plans = vec![plan];
            verify(home, Some(home), &plans)?;
            write(Some(home), &plans)?;
            return Ok(plans);
        }
        old_tool_names(home, notices);
        let Some(plan) = take_out(home)? else {
            return Ok(Vec::new());
        };
        let plans = vec![plan];
        verify(home, Some(home), &plans)?;
        write(Some(home), &plans)?;
        Ok(plans)
    }
}

fn two_registrations(home: &Path, reason: &str) -> String {
    format!(
        "{}: this folder cannot be taken out, because {reason}, and an entry beside it would register \
         Hypercoop twice",
        home.join(plugin::DIR).display()
    )
}

/// The removal of the registration an earlier setup made in `.claude.json`.
fn take_out(home: &Path) -> Result<Option<Plan>, String> {
    let path = home.join(CLAUDE_USER_MCP);
    let Some(before) = read_for_plan(&path)? else {
        return Ok(None);
    };
    if installed::lookup(&parse_json(&path, Some(&before))?, REGISTRATION).is_none() {
        return Ok(None);
    }
    let record = installed::load(home);
    let setting = record.settings.get(CLAUDE_USER_MCP);
    let fail = |err: String| at(&path, err);
    let parts = ["mcpServers", "hypercoop"];
    let mut after = edit::json_remove(&before, &parts, false).map_err(fail)?;
    if setting.is_some_and(|setting| setting.containers.contains("mcpServers")) {
        after = edit::json_remove(&after, &parts[..1], true).map_err(fail)?;
    }
    let delete = setting.is_some_and(|setting| setting.created)
        && parse_json(&path, Some(&after))? == json!({});
    let mut changes = Changes::default();
    changes.keys.push(REGISTRATION.into());
    let mut plan = Plan::new(path, Some(before), after, changes);
    if delete {
        plan.after = None;
    }
    Ok(Some(plan))
}

/// Permission rules and hook matchers that still name the tools as the entry did.
fn old_tool_names(home: &Path, notices: &mut Vec<String>) {
    fn find<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
        match value {
            Value::String(text) if text.contains("mcp__hypercoop") => found.push(text),
            Value::Array(items) => items.iter().for_each(|item| find(item, found)),
            Value::Object(entries) => entries.values().for_each(|item| find(item, found)),
            _ => {}
        }
    }
    for relative in [CLAUDE_SETTINGS, ".claude/settings.local.json"] {
        let path = home.join(relative);
        let Some(value) = read(&path)
            .ok()
            .flatten()
            .and_then(|text| parse_json(&path, Some(&text)).ok())
        else {
            continue;
        };
        let mut found = Vec::new();
        for key in ["permissions", "hooks"] {
            find(&value[key], &mut found);
        }
        for old in found {
            let new = old.replace("mcp__hypercoop", "mcp__plugin_hypercoop_hypercoop");
            notices.push(format!(
                "{}: change {old} to {new}; the tools have a new name.",
                path.display()
            ));
        }
    }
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

/// Hypercompact's block in the Codex configuration stays where it is; damaged markers stop the run.
pub(crate) fn check_codex_hc_markers(path: &Path, source: &str) -> Result<(), String> {
    // Only comments: the same text in a string is no marker.
    let comments = edit::comments(source, true);
    let find = |marker: &str| {
        let alone = |at: usize| source[..at].rsplit('\n').next().unwrap().trim().is_empty();
        let found: Vec<usize> = comments
            .iter()
            .filter(|(at, comment)| *comment == marker && alone(*at))
            .map(|(at, _)| *at)
            .collect();
        let all = comments
            .iter()
            .map(|(_, text)| text.matches(marker).count());
        (found, all.sum::<usize>())
    };
    let (begin, begins) = find(CODEX_HC_BEGIN);
    let (end, ends) = find(CODEX_HC_END);
    if begins == 0 && ends == 0 {
        return Ok(());
    }
    if begin.len() != 1 || end.len() != 1 || begins != 1 || ends != 1 {
        return Err(at(
            path,
            "malformed # BEGIN/END hypercompact-skills MCP markers in .codex/config.toml",
        ));
    }
    if begin[0] >= end[0] {
        return Err(at(
            path,
            "malformed # BEGIN/END hypercompact-skills MCP markers (END precedes BEGIN) in .codex/config.toml",
        ));
    }
    Ok(())
}

fn plan_codex(path: PathBuf, global: bool, force: bool) -> Result<Plan, String> {
    let before = read_for_plan(&path)?;
    let mut text = before.clone().unwrap_or_default();
    check_codex_hc_markers(&path, &text)?;
    let doc = parse_toml(&path, Some(&text))?;
    let mut changes = Changes::default();
    let mut args = Array::new();
    args.push("mcp");
    let fields: [(&str, TomlValue); 4] = [
        ("agents.max_threads", 6.into()),
        ("agents.max_depth", 1.into()),
        ("mcp_servers.hypercoop.command", "hypercoop".into()),
        ("mcp_servers.hypercoop.args", TomlValue::Array(args)),
    ];
    // Uninstall could not put a value back where a table has to be.
    for parent in [
        &["agents"][..],
        &["mcp_servers"],
        &["mcp_servers", "hypercoop"],
    ] {
        if global && force && toml_at(&doc, parent).is_some_and(|item| !item.is_table_like()) {
            return Err(at(&path, format!("{} is not a table", parent.join("."))));
        }
    }
    // An entry of the user's own under our name is not completed.
    let own = global
        && !force
        && toml_at(&doc, &["mcp_servers", "hypercoop"]).is_some()
        && !fields[2..].iter().all(|(key, value)| {
            toml_at(&doc, &key.split('.').collect::<Vec<_>>())
                .and_then(Item::as_value)
                .is_some_and(|existing| equivalent_toml(existing, value))
        });
    if own {
        changes.notes.push("mcp_servers.hypercoop".into());
    }
    for (key, value) in fields.into_iter().take(if own { 2 } else { 4 }) {
        let parts: Vec<_> = key.split('.').collect();
        let blocked = (1..parts.len())
            .any(|end| toml_at(&doc, &parts[..end]).is_some_and(|parent| !parent.is_table_like()));
        let existing = toml_at(&doc, &parts);
        if existing
            .and_then(Item::as_value)
            .is_some_and(|existing| equivalent_toml(existing, &value))
        {
            continue;
        }
        if (blocked || existing.is_some()) && !force {
            changes.notes.push(key.into());
            continue;
        }
        text = edit::toml_set(&text, &parts, &value).map_err(|err| at(&path, err))?;
        changes.keys.push(key.into());
    }
    Ok(Plan::new(path, before, text, changes))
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

fn plan_mcp(path: PathBuf, global: bool, force: bool) -> Result<Plan, String> {
    if global && !force {
        let before = read_for_plan(&path)?;
        let config = parse_json(&path, before.as_deref())?;
        // An entry of the user's own under our name is not completed.
        if installed::lookup(&config, REGISTRATION).is_some_and(|entry| {
            entry.get("command") != Some(&json!("hypercoop"))
                || entry.get("args") != Some(&json!(["mcp"]))
        }) {
            let mut changes = Changes::default();
            changes.notes.push(REGISTRATION.into());
            return Ok(Plan::new(path, before, String::new(), changes));
        }
    }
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
    let mut text = before
        .clone()
        .unwrap_or_else(|| format!("{{\n  \"$schema\": \"{OPENCODE_SCHEMA}\"\n}}\n"));
    // Comments and trailing commas are allowed here.
    CstRootNode::parse(&text, &ParseOptions::default()).map_err(|err| at(&path, err))?;
    let value = parse_jsonc(&path, Some(&text))?;
    let mut changes = Changes::default();
    edit_opencode_mcp(&path, &value, &mut text, force, &mut changes)?;
    let mut item = None;
    if let Some(home) = home {
        let rule = home.join(".agents/rules/workflow.md").display().to_string();
        edit_opencode_instructions(&path, &value, &mut text, &rule, force, &mut changes)?;
        item = Some(rule);
    }
    let mut plan = Plan::new(path, before, text, changes);
    plan.item = item;
    Ok(plan)
}

fn edit_opencode_mcp(
    path: &Path,
    config: &Value,
    text: &mut String,
    force: bool,
    changes: &mut Changes,
) -> Result<(), String> {
    let mut target = &["mcp", "servers", "hypercoop"][..];
    let mut key = "mcp.servers.hypercoop";
    if let Some(mcp) = config.get("mcp") {
        if opencode_registered(config) {
            return Ok(());
        }
        let Some(entries) = mcp.as_object() else {
            if force {
                return set_opencode(path, text, target, key, changes);
            }
            changes.notes.push("mcp".into());
            return Ok(());
        };
        let legacy = entries.iter().any(|(name, entry)| {
            name != "servers"
                && name != "timeout"
                && entry.is_object()
                && (entry.get("type").is_some() || entry.get("command").is_some())
        });
        if legacy {
            target = &["mcp", "hypercoop"];
            key = "mcp.hypercoop";
        } else if !force && entries.get("servers").is_some_and(|it| !it.is_object()) {
            changes.notes.push("mcp.servers".into());
            return Ok(());
        }
        if !force && let Some(existing) = installed::lookup(config, key) {
            let mut enabled = existing.clone();
            let disabled = existing.get("enabled").and_then(Value::as_bool) == Some(false) && {
                enabled["enabled"] = json!(true);
                opencode_entry_registered(&enabled)
            };
            changes.notes.push(if disabled {
                format!("{key} (enabled: false)")
            } else {
                key.into()
            });
            return Ok(());
        }
    }
    set_opencode(path, text, target, key, changes)
}

fn set_opencode(
    path: &Path,
    text: &mut String,
    target: &[&str],
    key: &str,
    changes: &mut Changes,
) -> Result<(), String> {
    *text = edit::json_set(text, target, opencode_entry()).map_err(|err| at(path, err))?;
    changes.keys.push(key.into());
    Ok(())
}

fn edit_opencode_instructions(
    path: &Path,
    config: &Value,
    text: &mut String,
    rule: &str,
    force: bool,
    changes: &mut Changes,
) -> Result<(), String> {
    let list = || CstInputValue::Array(vec![rule.into()]);
    let key = ["instructions"];
    let after = match config.get("instructions") {
        None => edit::json_set(text, &key, list()),
        Some(Value::Array(items)) if items.iter().any(|item| item == rule) => return Ok(()),
        Some(Value::Array(_)) => edit::json_push(text, &key, rule),
        Some(_) if force => edit::json_set(text, &key, list()),
        Some(_) => {
            changes.notes.push("instructions".into());
            return Ok(());
        }
    };
    *text = after.map_err(|err| at(path, err))?;
    changes.keys.push("instructions".into());
    Ok(())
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

/// Splices the fields in, so that order, layout and line endings of the file survive.
fn plan_json(path: PathBuf, fields: &[(&str, Value)], force: bool) -> Result<Plan, String> {
    let before = read_for_plan(&path)?;
    // Strict JSON: these clients do not accept comments.
    let config = parse_json(&path, before.as_deref())?;
    let mut text = before.clone().unwrap_or_else(|| "{\n}\n".into());
    let mut changes = Changes::default();
    let mut item = None;
    for (key, value) in fields {
        let parts: Vec<_> = key.split('.').collect();
        let fail = |err: String| at(&path, err);
        let blocked = (1..parts.len()).any(|end| {
            installed::lookup(&config, &parts[..end].join("."))
                .is_some_and(|parent| !parent.is_object())
        });
        let existing = installed::lookup(&config, key);
        if *key == CLAUDE_ENABLED {
            item = Some("hypercoop".into());
        }
        if *key == CLAUDE_ENABLED
            && let Some(list) = existing.and_then(Value::as_array)
        {
            let ours = list.iter().filter(|entry| *entry == "hypercoop").count();
            if ours == 0 {
                text = edit::json_push(&text, &parts, "hypercoop").map_err(fail)?;
            }
            for _ in 1..ours {
                text = edit::json_remove_item(&text, &parts, "hypercoop").map_err(fail)?;
            }
            if ours != 1 {
                changes.keys.push((*key).into());
            }
            continue;
        }
        if existing == Some(value) {
            continue;
        }
        if (blocked || existing.is_some()) && !force {
            changes.notes.push((*key).into());
            continue;
        }
        text = edit::json_set(&text, &parts, input(value)).map_err(fail)?;
        changes.keys.push((*key).into());
    }
    let mut plan = Plan::new(path, before, text, changes);
    plan.item = item;
    Ok(plan)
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
        // Our lines go in where they belong; the block and the rest keep their place.
        let expected = format!(
            "{initial}max_depth = 1\r\n\r\n[mcp_servers.hypercoop]\r\ncommand = \"hypercoop\"\r\nargs = [\"mcp\"]\r\n"
        );
        fs::write(&codex_path, &initial).unwrap();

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
        assert_eq!(updated, expected);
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
        assert_eq!(forced, expected);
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
        assert_eq!(plan.after.as_deref(), Some("{\"mcp\": 5}"));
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
        assert!(plan.after.unwrap().contains("\"instructions\": \"a.md\""));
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
