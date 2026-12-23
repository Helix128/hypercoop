//! `hypercoop uninstall`: removes what Hypercoop installed for the user and nothing else.
//!
//! Everything is read and planned before the first change. Projects are never touched.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::{self, BufRead, IsTerminal, Read, Write},
    path::{Component, Path, PathBuf},
};

use serde_json::{Value, json};

use crate::{
    edit,
    emitters::{self, Target},
    init,
    installed::{self, Record, Setting, config_value, lookup, registrations, released, within},
    plugin, setup,
};

const CLIENTS: [&str; 4] = ["codex", "claude", "agy", "opencode"];
const RULES: &str = ".agents/rules/workflow.md";
const DEPTH: &str = "env.CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH";

pub struct Options {
    target: Target,
    dry_run: bool,
    yes: bool,
    force: bool,
    purge: bool,
}

pub fn parse(mut args: &[OsString]) -> Option<Options> {
    let mut target = None;
    let (mut dry_run, mut yes, mut force, mut purge) = (false, false, false, false);
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        match flag.to_str()? {
            "--target" if target.is_none() => {
                let (name, rest) = args.split_first()?;
                target = Some(Target::parse(name.to_str()?)?);
                args = rest;
            }
            "--dry-run" if !dry_run => dry_run = true,
            "--yes" if !yes => yes = true,
            "--force" if !force => force = true,
            "--purge" if !purge => purge = true,
            _ => return None,
        }
    }
    let target = target.unwrap_or(Target::All);
    // Saved data belongs to no single client.
    if purge && !matches!(target, Target::All) {
        return None;
    }
    Some(Options {
        target,
        dry_run,
        yes,
        force,
        purge,
    })
}

/// One change to one file: `after` of `None` deletes it.
struct Change {
    relative: String,
    before: Vec<u8>,
    after: Option<String>,
    /// The settings that leave a configuration file.
    keys: Vec<String>,
    /// The settings that get their earlier value back.
    back: Vec<String>,
}

#[derive(Default)]
struct Plan {
    changes: Vec<Change>,
    /// What stays, and why.
    kept: Vec<(String, String)>,
    /// Recorded files that are already gone.
    gone: Vec<String>,
    /// What the record still has to know about each configuration file afterwards.
    settings: BTreeMap<String, Option<Setting>>,
}

enum Found {
    Missing,
    Link,
    Other,
    File(Vec<u8>),
}

fn inspect(home: &Path, relative: &str) -> Result<Found, String> {
    let path = home.join(relative);
    let fail = |error: io::Error| format!("{}: {error}", path.display());
    if init::checked_relative_parents(home, Path::new(relative)).is_err() {
        return Ok(if fs::symlink_metadata(&path).is_ok() {
            Found::Link
        } else {
            Found::Missing
        });
    }
    match fs::symlink_metadata(&path) {
        Ok(entry) if init::is_link(&entry) => Ok(Found::Link),
        Ok(entry) if entry.is_file() => Ok(Found::File(fs::read(&path).map_err(fail)?)),
        Ok(_) => Ok(Found::Other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Found::Missing),
        Err(error) => Err(fail(error)),
    }
}

/// The clients that read a file of this path, none for a path that is not ours to remove.
fn readers(relative: &str) -> &'static [&'static str] {
    let plain = Path::new(relative)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let roots: [(&str, &[&str]); 4] = [
        (".codex/", &["codex"]),
        (".claude/", &["claude"]),
        (".config/opencode/", &["opencode"]),
        (".agents/", &["codex", "opencode"]),
    ];
    roots
        .into_iter()
        .find(|(root, _)| plain && relative.starts_with(root))
        .map_or(&[], |(_, clients)| clients)
}

fn settings_files(client: &str) -> &'static [&'static str] {
    match client {
        "codex" => &[setup::CODEX],
        "claude" => &[setup::CLAUDE_USER_MCP, setup::CLAUDE_SETTINGS],
        "agy" => &[setup::AGY_MCP],
        _ => &[
            ".config/opencode/opencode.json",
            ".config/opencode/opencode.jsonc",
        ],
    }
}

/// The settings `setup --global` adds besides the registration, with their values.
fn defaults(home: &Path, relative: &str) -> Vec<(&'static str, Value)> {
    if relative == setup::CODEX {
        vec![
            ("agents.max_threads", json!(6)),
            ("agents.max_depth", json!(1)),
        ]
    } else if relative == setup::CLAUDE_SETTINGS {
        vec![(DEPTH, json!("3"))]
    } else if relative.starts_with(".config/opencode/") {
        let rule = home.join(RULES);
        vec![("instructions", json!(rule.display().to_string()))]
    } else {
        Vec::new()
    }
}

fn runs_hypercoop(command: Option<&Value>) -> bool {
    command.and_then(Value::as_str).is_some_and(|command| {
        matches!(
            command.rsplit(['/', '\\']).next(),
            Some("hypercoop" | "hypercoop.exe")
        )
    })
}

fn registered(home: &Path, client: &str) -> Result<bool, String> {
    for &relative in settings_files(client) {
        let Found::File(bytes) = inspect(home, relative)? else {
            continue;
        };
        let Some(value) = config_value(relative, &String::from_utf8_lossy(&bytes)) else {
            continue;
        };
        if registrations(relative).iter().any(|key| {
            lookup(&value, key).is_some_and(|entry| {
                runs_hypercoop(entry.get("command"))
                    || runs_hypercoop(entry.get("command").and_then(|command| command.get(0)))
            })
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `relative` is a rule, skill, agent profile or instruction file of a client.
fn hypercoop_writes(relative: &str) -> bool {
    let under = |folders: &[&str]| folders.iter().any(|folder| relative.starts_with(folder));
    init::is_managed_block_path(Path::new(relative))
        || (under(&[".claude/rules/", ".agents/rules/"]) && relative.ends_with(".md"))
        || (under(&[".claude/skills/", ".agents/skills/"]) && relative.ends_with("/SKILL.md"))
        || is_plugin_file(relative)
        || (under(&[
            ".claude/agents/",
            ".codex/agents/",
            ".config/opencode/agents/",
        ]) && (relative.ends_with(".md") || relative.ends_with(".toml")))
}

fn is_plugin_file(relative: &str) -> bool {
    plugin::FILES.iter().any(|(path, _)| *path == relative)
}

/// Every global path this or an earlier release wrote, and what the record names.
fn known_paths(record: &Record) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut paths: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for target in [Target::All, Target::Opencode] {
        for (path, output) in emitters::render_global(target)? {
            let digest = if init::is_managed_block_path(Path::new(&path)) {
                installed::block_digest(&output.content)
            } else {
                installed::digest(output.content.as_bytes())
            };
            paths.entry(path).or_default().insert(digest);
        }
    }
    for (path, content) in plugin::FILES {
        paths
            .entry(path.into())
            .or_default()
            .insert(installed::digest(content.as_bytes()));
    }
    for (path, _) in installed::shipped() {
        paths.entry(path.into()).or_default();
    }
    // A record naming anything else is not one that Hypercoop wrote.
    for path in record.files.keys().filter(|path| hypercoop_writes(path)) {
        paths.entry(path.clone()).or_default();
    }
    paths.retain(|path, _| !readers(path).is_empty());
    Ok(paths)
}

/// The Hypercoop block in an instruction file.
fn block(bytes: &[u8]) -> Option<(&str, usize, usize)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (start, end) = init::parse_managed_block(text).ok()??;
    Some((text, start, end))
}

/// Whether `init` left a trace of its own for this client (`.agents/` alone names none).
fn has_files(
    home: &Path,
    client: &str,
    paths: &BTreeMap<String, BTreeSet<String>>,
    record: &Record,
) -> Result<bool, String> {
    for (relative, current) in paths {
        if readers(relative) != [client] {
            continue;
        }
        let Found::File(bytes) = inspect(home, relative)? else {
            continue;
        };
        if init::is_managed_block_path(Path::new(relative)) {
            if block(&bytes).is_some() {
                return Ok(true);
            }
        } else {
            let digest = installed::digest(&bytes);
            if current.contains(&digest) || record.owns(relative, &digest) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn plan(home: &Path, selected: &[&str], force: bool, record: &Record) -> Result<Plan, String> {
    let paths = known_paths(record)?;
    let mut set_up = BTreeSet::new();
    let mut traces = BTreeSet::new();
    for client in CLIENTS {
        let files = has_files(home, client, &paths, record)?;
        if files {
            traces.insert(client);
        }
        if files || registered(home, client)? {
            set_up.insert(client);
        }
    }

    let mut plan = Plan::default();
    for (relative, current) in &paths {
        let readers = readers(relative);
        if !readers.iter().any(|client| selected.contains(client)) {
            continue;
        }
        let others: Vec<_> = readers
            .iter()
            .filter(|client| !selected.contains(client) && set_up.contains(*client))
            .copied()
            .collect();
        let managed = init::is_managed_block_path(Path::new(relative));
        let recorded = record.files.contains_key(relative);
        let bytes = match inspect(home, relative)? {
            Found::File(bytes) => bytes,
            Found::Missing => {
                plan.gone.push(relative.clone());
                continue;
            }
            Found::Link => {
                plan.keep(relative, "it is a link, which is never followed");
                continue;
            }
            Found::Other => {
                plan.keep(relative, "it is not a regular file");
                continue;
            }
        };
        if !others.is_empty() {
            plan.keep(relative, format!("{} still uses it", others.join(" and ")));
            continue;
        }
        if managed {
            let Some((text, start, end)) = block(&bytes) else {
                if String::from_utf8_lossy(&bytes).contains(emitters::BEGIN_MARKER) {
                    plan.keep(relative, "its Hypercoop markers are damaged");
                }
                continue;
            };
            let digest = installed::block_digest(&text[start..end]);
            if !force && !current.contains(&digest) && !record.owns(relative, &digest) {
                plan.keep(
                    relative,
                    "you edited the Hypercoop section (--force removes it)",
                );
                continue;
            }
            let after = without_block(text, start, end, relative, record);
            if let Some(after) = &after {
                only_the_block(text, after)
                    .map_err(|error| format!("{}: {error}", home.join(relative).display()))?;
            }
            plan.change(relative, bytes, after, Vec::new());
            continue;
        }
        let digest = installed::digest(&bytes);
        if current.contains(&digest) || record.owns(relative, &digest) {
            plan.change(relative, bytes, None, Vec::new());
        // In the plugin folder only the files that we wrote are ours to name or remove.
        } else if recorded
            || (!is_plugin_file(relative) && readers.iter().any(|client| traces.contains(client)))
        {
            if force {
                plan.change(relative, bytes, None, Vec::new());
            } else {
                plan.keep(relative, "you edited it (--force removes it)");
            }
        }
    }

    // An OpenCode entry that would point at nothing goes, whichever client is being removed.
    let rules_deleted = plan
        .changes
        .iter()
        .any(|change| change.relative == RULES && change.after.is_none());
    for client in CLIENTS {
        let chosen = selected.contains(&client);
        if !chosen && !(client == "opencode" && rules_deleted) {
            continue;
        }
        for &relative in settings_files(client) {
            plan_settings(home, relative, record, chosen, rules_deleted, &mut plan)?;
        }
    }
    let unloaded = plan
        .changes
        .iter()
        .any(|change| change.keys.iter().any(|key| key == "instructions"));
    for (relative, reason) in &mut plan.kept {
        if unloaded && relative == RULES {
            reason.push_str("; OpenCode no longer loads it");
        }
    }
    Ok(plan)
}

impl Plan {
    fn keep(&mut self, relative: &str, reason: impl Into<String>) {
        self.kept.push((relative.into(), reason.into()));
    }

    fn change(
        &mut self,
        relative: &str,
        before: Vec<u8>,
        after: Option<String>,
        keys: Vec<String>,
    ) {
        self.changes.push(Change {
            relative: relative.into(),
            before,
            after,
            keys,
            back: Vec::new(),
        });
    }
}

/// The instruction file without the block, `None` when nothing of the user's is left in it.
pub(crate) fn without_block(
    text: &str,
    start: usize,
    end: usize,
    relative: &str,
    record: &Record,
) -> Option<String> {
    let mut head = &text[..start];
    let tail = &text[end..];
    let preexisting = record.preexisting.contains(relative);
    // Take back the line break that was added in front of the block. A release without a record
    // always added one.
    if tail.is_empty()
        && (preexisting
            || !record.files.contains_key(relative)
            || head.ends_with("\n\n")
            || head.ends_with("\r\n\r\n"))
    {
        head = head
            .strip_suffix("\r\n")
            .or_else(|| head.strip_suffix('\n'))
            .unwrap_or(head);
    }
    let after = format!("{head}{tail}");
    (preexisting || !after.trim().is_empty()).then_some(after)
}

/// Fails unless everything outside the block is still there.
fn only_the_block(before: &str, after: &str) -> Result<(), &'static str> {
    let Ok(Some((start, end))) = init::parse_managed_block(before) else {
        return Err("damaged Hypercoop markers");
    };
    let rest = format!("{}{}", &before[..start], &before[end..]);
    let trim = |text: &str| text.trim_end_matches(['\r', '\n']).to_owned();
    if trim(&rest) == trim(after) {
        Ok(())
    } else {
        Err("the change would touch more than Hypercoop's block, so nothing was written")
    }
}

fn plan_settings(
    home: &Path,
    relative: &str,
    record: &Record,
    // Otherwise only the `instructions` entry of a deleted rules file is looked at.
    chosen: bool,
    rules_deleted: bool,
    plan: &mut Plan,
) -> Result<(), String> {
    let bytes = match inspect(home, relative)? {
        Found::File(bytes) => bytes,
        Found::Missing => {
            if chosen {
                plan.settings.insert(relative.into(), None);
            }
            return Ok(());
        }
        Found::Link => {
            plan.keep(relative, "it is a link, which is never followed");
            return Ok(());
        }
        Found::Other => {
            plan.keep(relative, "it is not a regular file");
            return Ok(());
        }
    };
    let path = home.join(relative);
    let fail = |error: &str| format!("{}: {error}", path.display());
    let text = std::str::from_utf8(&bytes).map_err(|_| fail("the file is not valid UTF-8"))?;
    if relative == setup::CODEX {
        setup::check_codex_hc_markers(&path, text)?;
    }
    let source = text.to_owned();
    let value = match config_value(relative, &source) {
        Some(value) => value,
        None if chosen => {
            return Err(fail(
                "the configuration cannot be read; fix it and run this again",
            ));
        }
        None => {
            plan.keep(relative, "it cannot be read, so it was not checked");
            return Ok(());
        }
    };

    let setting = record.settings.get(relative);
    let mut left = setting.cloned().unwrap_or_default();
    let (mut keys, mut back) = (Vec::new(), Vec::new());
    for (key, replaced) in setting.iter().flat_map(|setting| &setting.replaced) {
        if !chosen && !(rules_deleted && key == "instructions") {
            continue;
        }
        left.replaced.remove(key);
        if lookup(&value, key) == Some(&replaced.new) {
            left.added.retain(|added, _| !within(added, key));
            back.push(key.clone());
        } else if lookup(&value, key).is_some()
            && !left.added.keys().any(|added| within(added, key))
        {
            plan.keep(relative, format!("{key} stays: you changed it"));
        }
    }
    for &key in registrations(relative).iter().filter(|_| chosen) {
        // Gone, or it goes with the value that comes back in its place.
        let Some(entry) = lookup(&value, key)
            .filter(|_| !back.iter().any(|back| back != key && within(key, back)))
        else {
            left.forget(key);
            continue;
        };
        let Some(reason) = record.users(relative, key, entry) else {
            left.forget(key);
            keys.push(key.to_owned());
            continue;
        };
        plan.keep(relative, format!("{key} stays: {reason}"));
        if left.users.contains(key) {
            for (added, wanted) in setting.iter().flat_map(|setting| &setting.added) {
                if within(added, key) && lookup(&value, added) == Some(wanted) {
                    keys.push(added.clone());
                }
            }
            left.forget(key);
        }
        // Without a word about it, the next uninstall would take it for ours.
        if released(relative, entry) && !back.iter().chain(&keys).any(|gone| within(gone, key)) {
            left.users.insert(key.into());
        }
    }
    let mut item = None;
    for (key, default) in defaults(home, relative) {
        let Some(current) = lookup(&value, key) else {
            continue;
        };
        if (!chosen && key != "instructions") || back.iter().any(|back| within(key, back)) {
            continue;
        }
        let added = setting.and_then(|setting| setting.added.get(key));
        let holds = |wanted: &Value| match current.as_array() {
            Some(list) if key == "instructions" => list.contains(wanted),
            _ => current == wanted,
        };
        if key == "instructions" {
            // Without a record, only a rules file that goes in this run takes its entry along.
            let ours = added
                .filter(|added| holds(added))
                .or_else(|| (rules_deleted && holds(&default)).then_some(&default));
            if let Some(ours) = ours {
                item = ours.as_str().map(str::to_owned);
                keys.push(key.to_owned());
                left.added.remove(key);
            } else if added.is_some() {
                plan.keep(relative, format!("{key} stays: you changed it"));
            } else if holds(&default) {
                plan.keep(
                    relative,
                    format!("{key} stays: there is no record that setup added it"),
                );
            }
            continue;
        }
        match added {
            Some(added) if holds(added) => {
                keys.push(key.to_owned());
                left.added.remove(key);
            }
            Some(_) => plan.keep(relative, format!("{key} stays: you changed it")),
            None if holds(&default) => plan.keep(
                relative,
                format!("{key} stays: there is no record that setup added it"),
            ),
            None => {}
        }
    }
    if left.added.is_empty() && left.replaced.is_empty() {
        left = Setting {
            users: left.users,
            ..Setting::default()
        };
    }
    let left = Some(left).filter(|left| !left.is_empty());
    plan.settings.insert(relative.into(), left);
    if keys.is_empty() && back.is_empty() {
        return Ok(());
    }

    let containers: Vec<&str> = {
        let mut containers: Vec<&str> = setting
            .iter()
            .flat_map(|setting| setting.containers.iter().map(String::as_str))
            .filter(|key| !back.iter().any(|back| within(key, back)))
            .collect();
        // Innermost first.
        containers.sort_by_key(|key| std::cmp::Reverse(key.matches('.').count()));
        containers
    };
    let toml = relative.ends_with(".toml");
    let mut after = source.clone();
    for key in &back {
        let parts: Vec<_> = key.split('.').collect();
        let old = &setting.unwrap().replaced[key].old;
        after = edit::put_back(&after, &parts, toml, old).map_err(|error| fail(&error))?;
    }
    for key in &keys {
        let parts: Vec<_> = key.split('.').collect();
        after = if toml {
            edit::toml_remove(&after, &parts)
        } else if key == "instructions" {
            edit::json_remove_item(&after, &parts, item.as_deref().unwrap_or_default())
        } else {
            edit::json_remove(&after, &parts, false)
        }
        .map_err(|error| fail(&error))?;
    }
    for key in &containers {
        let parts: Vec<_> = key.split('.').collect();
        after = if toml {
            edit::toml_remove_empty(&after, &parts)
        } else {
            edit::json_remove(&after, &parts, true)
        }
        .map_err(|error| fail(&error))?;
    }
    keep_comments(&source, &mut after, toml);
    let changed = [&keys[..], &back].concat();
    if back.iter().any(|key| key == "instructions") {
        item = Some(home.join(RULES).display().to_string());
    }
    edit::check(relative, &source, &after, &changed, item.as_deref())
        .map_err(|error| fail(&error))?;
    let empty = if toml {
        after.trim().is_empty()
    } else {
        let rest = config_value(relative, &after);
        edit::comments(&after, false).is_empty()
            && (rest == Some(json!({})) || rest == Some(json!({"$schema": setup::OPENCODE_SCHEMA})))
    };

    // Give back the exact bytes of before setup when only line breaks at the end differ, or the
    // braces that an empty OpenCode file got.
    if let Some(before) = setting.and_then(|setting| setting.before.as_deref()) {
        let trimmed = after.trim_end_matches(['\r', '\n']).to_owned();
        let eol = if after.contains("\r\n") { "\r\n" } else { "\n" };
        let head = after
            .strip_suffix(&format!("{{{eol}}}{eol}"))
            .map(|head| [head, head.strip_suffix(eol).unwrap_or(head)].map(str::to_owned));
        if let Some(exact) = [after.clone(), trimmed]
            .into_iter()
            .chain(head.into_iter().flatten())
            .find(|candidate| installed::digest(candidate.as_bytes()) == before)
        {
            after = exact;
        }
    }
    let delete = empty && setting.is_some_and(|setting| setting.created);
    plan.change(relative, bytes, (!delete).then_some(after), keys);
    plan.changes.last_mut().unwrap().back = back;
    Ok(())
}

/// Puts the comments that left with a removed table or key at the end of the file.
fn keep_comments(before: &str, after: &mut String, toml: bool) {
    let mut present = edit::comments(after, toml);
    let mut lost = String::new();
    for (_, comment) in edit::comments(before, toml) {
        match present.iter().position(|(_, kept)| *kept == comment) {
            Some(found) => {
                present.swap_remove(found);
            }
            None => {
                lost.push_str(comment);
                lost.push('\n');
            }
        }
    }
    if lost.is_empty() {
        return;
    }
    let eol = if before.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if !after.is_empty() && !after.ends_with('\n') {
        after.push_str(eol);
    }
    after.push_str(&lost.replace('\n', eol));
}

/// Saved session links and credentials, and the databases that must stay.
#[derive(Default)]
struct Saved {
    folder: Option<PathBuf>,
    files: Vec<PathBuf>,
    databases: Vec<PathBuf>,
    /// The sessions' folder when it lies outside an overridden home.
    outside: Option<PathBuf>,
}

/// A database, or one of the files SQLite keeps beside it.
fn is_database(path: &Path, recorded: Option<&Path>) -> bool {
    let name = path.to_string_lossy();
    let base = ["-wal", "-shm", "-journal"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(&name);
    let base = Path::new(base);
    let sqlite = |path: &Path| {
        let mut header = [0; 16];
        fs::File::open(path)
            .and_then(|mut file| file.read_exact(&mut header))
            .is_ok_and(|()| &header == b"SQLite format 3\0")
    };
    recorded == Some(base)
        || base.extension().is_some_and(|extension| {
            ["sqlite", "sqlite3", "db"]
                .iter()
                .any(|known| extension == *known)
        })
        || sqlite(base)
        || sqlite(path)
}

/// Nothing outside the home being uninstalled is ever deleted, so an overridden home has its own
/// folder; otherwise it is the one the session commands write.
fn saved_data(home: &Path) -> Result<Saved, String> {
    let mut saved = Saved::default();
    let sessions = hypercoop::session_client::default_secret_path("x")
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let overridden = std::env::var_os("HYPERCOOP_HOME").is_some()
        && user.map(PathBuf::from).as_deref() != Some(home);
    let folder = if overridden {
        let own = home.join(".config/hypercoop");
        saved.outside = sessions.filter(|folder| *folder != own && folder.is_dir());
        own
    } else {
        let Some(folder) = sessions else {
            return Ok(saved);
        };
        folder
    };
    let recorded = fs::read(folder.join("local-server.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<hypercoop::local_server::Record>(&bytes).ok())
        .map(|record| record.db);
    if let Some(database) = recorded.as_ref().filter(|path| path.is_file()) {
        saved.databases.push(database.clone());
    }
    if !fs::symlink_metadata(&folder).is_ok_and(|entry| entry.is_dir() && !init::is_link(&entry)) {
        return Ok(saved);
    }
    let record = home.join(installed::RECORD);
    let backups = home.join(installed::BACKUPS);
    let mut folders = vec![folder.clone()];
    while let Some(current) = folders.pop() {
        let fail = |error: io::Error| format!("{}: {error}", current.display());
        for entry in fs::read_dir(&current).map_err(fail)? {
            let path = entry.map_err(fail)?.path();
            let entry = fs::symlink_metadata(&path).map_err(fail)?;
            if init::is_link(&entry) || path == record || path == backups {
                continue;
            }
            if entry.is_dir() {
                folders.push(path);
            } else if is_database(&path, recorded.as_deref()) {
                if !saved.databases.contains(&path) {
                    saved.databases.push(path);
                }
            } else {
                saved.files.push(path);
            }
        }
    }
    saved.folder = Some(folder);
    Ok(saved)
}

/// Returns `false` when nothing was changed for lack of a confirmation.
pub fn run(options: &Options) -> Result<bool, String> {
    let home = setup::home()?;
    let saved = saved_data(&home)?;
    let program =
        std::env::current_exe().map_err(|error| format!("hypercoop uninstall: {error}"))?;
    let link = program_link(&program);
    let mut terminal = io::stdin().is_terminal().then(|| io::stdin().lock());
    let input = terminal.as_mut().map(|input| input as &mut dyn BufRead);
    execute(options, &home, &program, link.as_deref(), &saved, input)
}

/// The link the program was started through. `current_exe` already names what it points to, so
/// the path as typed, or found on `PATH`, has to be looked at.
fn program_link(program: &Path) -> Option<PathBuf> {
    let is_link = |path: &Path| fs::symlink_metadata(path).is_ok_and(|entry| init::is_link(&entry));
    if is_link(program) {
        return Some(program.to_path_buf());
    }
    let typed = PathBuf::from(std::env::args_os().next()?);
    let typed = if typed.components().count() > 1 {
        typed
    } else {
        let name = typed.into_os_string();
        std::env::split_paths(&std::env::var_os("PATH")?).find_map(|folder| {
            let mut full = name.clone();
            if !Path::new(&name).extension().is_some_and(|ext| ext == "exe") {
                full.push(std::env::consts::EXE_SUFFIX);
            }
            Some(folder.join(full)).filter(|path| path.is_file())
        })?
    };
    is_link(&typed).then(|| std::path::absolute(&typed).unwrap_or(typed))
}

/// `input` is where the answer is read from; `None` when nobody can be asked.
fn execute(
    options: &Options,
    home: &Path,
    program: &Path,
    link: Option<&Path>,
    saved: &Saved,
    input: Option<&mut dyn BufRead>,
) -> Result<bool, String> {
    let all = matches!(options.target, Target::All);
    let selected: &[&str] = match options.target {
        Target::Codex => &["codex"],
        Target::Claude => &["claude"],
        Target::Agy => &["agy"],
        Target::Opencode => &["opencode"],
        Target::All => &CLIENTS,
    };
    let mut record = installed::load(home);
    let mut plan = plan(home, selected, options.force, &record)?;
    if let Some(link) = link.filter(|_| all) {
        plan.keep(
            &link.to_string_lossy(),
            "it is a link, so neither it nor the program it points to is deleted",
        );
    }
    let program = (all && link.is_none()).then_some(program);
    let purged: &[PathBuf] = if options.purge { &saved.files } else { &[] };
    for change in &plan.changes {
        let path = home.join(&change.relative);
        if fs::symlink_metadata(&path).is_ok_and(|entry| entry.permissions().readonly()) {
            return Err(format!(
                "{}: the file is read-only, so nothing was changed",
                path.display()
            ));
        }
    }

    let mut shared: Vec<&str> = selected
        .iter()
        .flat_map(|client| settings_files(client).iter().copied())
        .collect();
    shared.extend(
        [
            (".codex/AGENTS.md", "codex"),
            (".claude/CLAUDE.md", "claude"),
        ]
        .iter()
        .filter(|(_, client)| selected.contains(client))
        .map(|(path, _)| *path),
    );
    // A copy goes once its file is clean; where something stays, the copy stays and is named.
    let stays = |relative: &&str| plan.kept.iter().any(|(kept, _)| kept == *relative);
    let cleaned: Vec<PathBuf> = shared
        .iter()
        .filter(|relative| !stays(relative))
        .map(|relative| installed::copy_path(home, relative))
        .collect();
    let mut copies: Vec<PathBuf> = cleaned
        .iter()
        .filter(|path| path.is_file())
        .cloned()
        .collect();
    let mut left: Vec<PathBuf> = shared
        .iter()
        .filter(|relative| stays(relative))
        .map(|relative| installed::copy_path(home, relative))
        .filter(|path| path.is_file())
        .collect();
    if options.purge {
        left.clear();
        copies = fs::read_dir(home.join(installed::BACKUPS))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect();
    }
    if selected.contains(&"claude") {
        report_disabled_plugin(home);
    }

    if plan.changes.is_empty() && purged.is_empty() && copies.is_empty() && plan.kept.is_empty() {
        println!("Nothing of Hypercoop's setup was left to remove.");
    }
    if !plan.changes.is_empty() || !purged.is_empty() || !copies.is_empty() || program.is_some() {
        println!("Hypercoop will remove:");
        for change in &plan.changes {
            println!("  {}", describe(home, change));
        }
        for path in purged.iter().chain(&copies) {
            println!("  {}", path.display());
        }
        if let Some(program) = &program {
            println!("  {} (the program)", program.display());
        }
    } else {
        if options.yes && !options.dry_run {
            let known = record.clone();
            forget(&[], &[], &plan, &mut record);
            if record != known {
                installed::save(home, &record)?;
            }
        }
        report_kept(home, &plan, saved, options.purge);
        report_copies(&left);
        return Ok(true);
    }
    if options.dry_run {
        report_kept(home, &plan, saved, options.purge);
        report_copies(&left);
        println!("This was a dry run: nothing was changed.");
        return Ok(true);
    }
    if !options.yes && !confirmed(input)? {
        println!("Nothing was changed. Add --yes to remove the items above.");
        return Ok(false);
    }

    let mut folders = BTreeSet::new();
    for change in &plan.changes {
        folders.extend(home.join(&change.relative).parent().map(Path::to_path_buf));
    }
    for path in purged.iter().map(PathBuf::as_path).chain(program) {
        folders.extend(path.parent().map(Path::to_path_buf));
    }
    folders.extend(
        home.join(installed::RECORD)
            .parent()
            .filter(|folder| folder.is_dir())
            .map(Path::to_path_buf),
    );
    // Trying is the only check that holds for every platform and access list.
    for folder in &folders {
        tempfile::NamedTempFile::new_in(folder).map_err(|error| {
            format!(
                "{}: this folder cannot be written ({error}), so nothing was changed",
                folder.display()
            )
        })?;
    }

    let mut done = Vec::new();
    let result = (|| {
        let mut applied = 0;
        let outcome = apply(home, &plan, &shared, &mut applied);
        let (changed, pending) = plan.changes.split_at(applied);
        done.extend(changed.iter().map(|change| describe(home, change)));
        forget(changed, pending, &plan, &mut record);
        let saving = installed::save(home, &record);
        outcome.and(saving)?;
        // Also the copies this run made.
        for path in copies.iter().chain(&cleaned) {
            match fs::remove_file(path) {
                Ok(()) if copies.contains(path) => done.push(path.display().to_string()),
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(format!("{}: {error}", path.display()));
                }
                _ => {}
            }
        }
        // Both fail, as intended, when they hold anything else.
        let backups = home.join(installed::BACKUPS);
        let _ = fs::remove_dir(&backups);
        let _ = fs::remove_dir(backups.parent().unwrap());
        for path in purged {
            fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))?;
            done.push(path.display().to_string());
        }
        if options.purge
            && let Some(folder) = &saved.folder
        {
            remove_empty(folder);
        }
        if let Some(program) = program {
            delete_program(program).map_err(|error| {
                format!(
                    "{}: the program could not be deleted: {error}",
                    program.display()
                )
            })?;
            done.push(format!("{} (the program)", program.display()));
        }
        Ok::<_, String>(())
    })();
    if let Err(error) = result {
        if done.is_empty() {
            return Err(error);
        }
        return Err(format!(
            "Already removed:\n  {}\n{error}\nRun `hypercoop uninstall` again to finish.",
            done.join("\n  ")
        ));
    }

    println!("Removed:");
    for line in &done {
        println!("  {line}");
    }
    report_kept(home, &plan, saved, options.purge);
    report_copies(&left);
    Ok(true)
}

fn report_copies(copies: &[PathBuf]) {
    for path in copies {
        println!(
            "A private copy from before the first change stays: {}",
            path.display()
        );
    }
}

/// The user's choice to disable the plugin is theirs and stays.
fn report_disabled_plugin(home: &Path) {
    let relative = setup::CLAUDE_SETTINGS;
    let disabled = fs::read_to_string(home.join(relative))
        .ok()
        .and_then(|text| config_value(relative, &text))
        .is_some_and(|value| value["enabledPlugins"][plugin::ID] == false);
    if disabled {
        println!(
            "{}: enabledPlugins {} stays: you disabled the plugin.",
            home.join(relative).display(),
            plugin::ID
        );
    }
}

fn describe(home: &Path, change: &Change) -> String {
    let path = home.join(&change.relative).display().to_string();
    if !change.keys.is_empty() || !change.back.is_empty() {
        let back = change.back.iter().map(|key| format!("{key} as it was"));
        let parts: Vec<_> = change.keys.iter().cloned().chain(back).collect();
        format!("{path}: {}", parts.join(", "))
    } else if change.after.is_some() {
        format!("{path}: the Hypercoop section")
    } else {
        path
    }
}

fn report_kept(home: &Path, plan: &Plan, saved: &Saved, purge: bool) {
    if !plan.kept.is_empty() {
        println!("Kept:");
        for (relative, reason) in &plan.kept {
            println!("  {}: {reason}", home.join(relative).display());
        }
    }
    if let Some(folder) = &saved.folder
        && !purge
        && !saved.files.is_empty()
    {
        println!(
            "Your session links and credentials stay in {} (--purge deletes them).",
            folder.display()
        );
    }
    if let Some(folder) = &saved.outside {
        println!(
            "Session links and credentials in {} are outside HYPERCOOP_HOME and stay.",
            folder.display()
        );
    }
    for database in &saved.databases {
        println!(
            "The session database stays: {} (it is never deleted).",
            database.display()
        );
    }
}

fn confirmed(input: Option<&mut dyn BufRead>) -> Result<bool, String> {
    let Some(input) = input else {
        return Ok(false);
    };
    print!("Continue? [y/N] ");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut answer = String::new();
    input
        .read_line(&mut answer)
        .map_err(|error| error.to_string())?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// `applied` counts the changes made, also when a later one fails.
fn apply(home: &Path, plan: &Plan, shared: &[&str], applied: &mut usize) -> Result<(), String> {
    let mut staged = Vec::new();
    for change in &plan.changes {
        let path = home.join(&change.relative);
        let fail = |error: io::Error| format!("{}: {error}", path.display());
        let temporary = match &change.after {
            Some(after) => {
                let mut temporary =
                    tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(fail)?;
                temporary.write_all(after.as_bytes()).map_err(fail)?;
                let permissions = fs::symlink_metadata(&path).map_err(fail)?.permissions();
                temporary
                    .as_file()
                    .set_permissions(permissions)
                    .map_err(fail)?;
                Some(temporary)
            }
            None => None,
        };
        staged.push((change, path, temporary));
    }
    for (change, path, temporary) in staged {
        let fail = |error: io::Error| format!("{}: {error}", path.display());
        if !matches!(inspect(home, &change.relative)?, Found::File(bytes) if bytes == change.before)
        {
            return Err(format!("{}: changed since preflight", path.display()));
        }
        if shared.contains(&change.relative.as_str()) {
            installed::keep_copy(home, &change.relative)?;
        }
        match temporary {
            Some(temporary) => {
                temporary
                    .persist(&path)
                    .map_err(|error| fail(error.error))?;
            }
            None => {
                fs::remove_file(&path).map_err(fail)?;
                // Fails, as intended, at the first folder that holds anything else.
                for folder in Path::new(&change.relative).ancestors().skip(1) {
                    if folder.as_os_str().is_empty()
                        || folder == Path::new(".config")
                        || fs::remove_dir(home.join(folder)).is_err()
                    {
                        break;
                    }
                }
            }
        }
        *applied += 1;
    }
    Ok(())
}

/// Drops from the record what is no longer there.
fn forget(changed: &[Change], pending: &[Change], plan: &Plan, record: &mut Record) {
    let removed = changed
        .iter()
        .filter(|change| change.keys.is_empty() && change.back.is_empty())
        .map(|change| &change.relative);
    for relative in removed.chain(plan.gone.iter().filter(|_| pending.is_empty())) {
        record.files.remove(relative);
        record.preexisting.remove(relative);
    }
    for (relative, left) in &plan.settings {
        if pending.iter().any(|change| change.relative == *relative) {
            continue;
        }
        match left {
            Some(left) => record.settings.insert(relative.clone(), left.clone()),
            None => record.settings.remove(relative),
        };
    }
}

/// Removes the folder and its subfolders where they are empty.
fn remove_empty(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            remove_empty(&entry.path());
        }
    }
    let _ = fs::remove_dir(folder);
}

/// Deletes the program at `exe`, and the copy an update moved aside on Windows.
fn delete_program(exe: &Path) -> io::Result<()> {
    if exe.extension().is_some_and(|extension| extension == "exe") {
        // Best effort: an earlier program may still be running from it.
        let _ = fs::remove_file(exe.with_extension("exe.old"));
    }
    delete_running(exe)
}

#[cfg(not(windows))]
fn delete_running(exe: &Path) -> io::Result<()> {
    fs::remove_file(exe)
}

/// Windows cannot delete a running program but can rename it: move it into a folder of its own and
/// leave a hidden PowerShell to delete both once this process has ended.
#[cfg(windows)]
fn delete_running(exe: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = "Wait-Process -Id ([int]$env:HC_UNINSTALL_PID) -Timeout 30 -ErrorAction SilentlyContinue; for ($i = 0; $i -lt 50; $i++) { Remove-Item -LiteralPath $env:HC_UNINSTALL_IMAGE -Force -ErrorAction SilentlyContinue; if (!(Test-Path -LiteralPath $env:HC_UNINSTALL_IMAGE)) { break }; Start-Sleep -Milliseconds 200 }; Remove-Item -LiteralPath $env:HC_UNINSTALL_STAGE -Force -ErrorAction SilentlyContinue";

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("SystemRoot is not set to an absolute path"))?;
    let stage = tempfile::Builder::new()
        .prefix(".hypercoop-uninstall-")
        .tempdir_in(exe.parent().unwrap())?
        .keep();
    let staged = stage.join(exe.file_name().unwrap());
    if let Err(error) = crate::update::rename_program(exe, &staged) {
        let _ = fs::remove_dir(&stage);
        return Err(error);
    }
    let started = Command::new(system_root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SCRIPT,
        ])
        .env("HC_UNINSTALL_PID", std::process::id().to_string())
        .env("HC_UNINSTALL_STAGE", &stage)
        .env("HC_UNINSTALL_IMAGE", &staged)
        .current_dir(&system_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(error) = started {
        let _ = crate::update::rename_program(&staged, exe);
        let _ = fs::remove_dir(&stage);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn deleting_the_program_also_removes_what_an_update_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("hypercoop.exe");
        fs::write(&exe, "program").unwrap();
        fs::write(dir.path().join("hypercoop.exe.old"), "old").unwrap();
        delete_program(&exe).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn only_a_yes_at_the_prompt_removes() {
        for (answer, removed) in [("y\n", true), ("n\n", false), ("\n", false), ("", false)] {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path();
            let rules = emitters::render_global(Target::Claude).unwrap();
            let relative = ".claude/rules/workflow.md";
            fs::create_dir_all(home.join(".claude/rules")).unwrap();
            fs::write(home.join(relative), &rules[relative].content).unwrap();
            let program = home.join("hypercoop");
            fs::write(&program, "program").unwrap();

            let options = parse(&[]).unwrap();
            let mut input = io::Cursor::new(answer);
            let done = execute(
                &options,
                home,
                &program,
                None,
                &Saved::default(),
                Some(&mut input),
            );
            assert_eq!(done, Ok(removed), "{answer:?}");
            assert_eq!(home.join(relative).exists(), !removed, "{answer:?}");
            assert_eq!(program.exists(), !removed, "{answer:?}");
        }
    }

    /// Answers yes, after changing a file that was already planned.
    struct Meddle(io::Cursor<&'static str>, PathBuf);

    impl io::Read for Meddle {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl BufRead for Meddle {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            fs::write(&self.1, "changed meanwhile")?;
            self.0.fill_buf()
        }

        fn consume(&mut self, amount: usize) {
            self.0.consume(amount);
        }
    }

    #[test]
    fn a_failure_midway_says_what_is_gone_and_a_second_run_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let outputs = emitters::render_global(Target::Claude).unwrap();
        for (relative, output) in &outputs {
            fs::create_dir_all(home.join(relative).parent().unwrap()).unwrap();
            fs::write(home.join(relative), &output.content).unwrap();
        }
        let program = home.join("hypercoop");
        fs::write(&program, "program").unwrap();
        let relative = ".claude/rules/workflow.md";
        let rules = home.join(relative);
        let options = parse(&[]).unwrap();

        let mut input = Meddle(io::Cursor::new("y\n"), rules.clone());
        let error = execute(
            &options,
            home,
            &program,
            None,
            &Saved::default(),
            Some(&mut input),
        )
        .unwrap_err();
        let gone = home.join(".claude/CLAUDE.md");
        assert!(!gone.exists() && program.exists(), "{error}");
        assert!(error.contains("Already removed:"), "{error}");
        assert!(error.contains(&gone.display().to_string()), "{error}");
        assert!(error.contains("again to finish"), "{error}");

        fs::write(&rules, &outputs[relative].content).unwrap();
        let mut input = io::Cursor::new("y\n");
        let done = execute(
            &options,
            home,
            &program,
            None,
            &Saved::default(),
            Some(&mut input),
        );
        assert_eq!(done, Ok(true));
        assert!(!rules.exists() && !program.exists());
    }

    #[test]
    fn a_path_outside_the_client_folders_is_never_ours() {
        for path in [".claude/../x", "/etc/passwd", "docs/PRD.md", ".claude.json"] {
            assert!(readers(path).is_empty(), "{path}");
        }
        assert_eq!(readers(".agents/rules/workflow.md"), ["codex", "opencode"]);
    }
}
