//! What Hypercoop wrote under the user's home, so that it can be refreshed and removed.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const RECORD: &str = ".config/hypercoop/installed.json";
const SHIPPED: &str = include_str!("shipped-global.txt");

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// SHA-256 of each rule, skill, profile and managed block that `init --global` wrote.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Instruction files that existed before the managed block was appended.
    #[serde(default)]
    pub preexisting: BTreeSet<String>,
    /// What `setup --global` added to each client configuration.
    #[serde(default)]
    pub settings: BTreeMap<String, Setting>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    /// `setup` created the file.
    pub created: bool,
    /// Digest of the file before the first change, to give it back byte for byte.
    pub before: Option<String>,
    pub added: BTreeMap<String, Value>,
    /// Tables, objects and lists that did not exist either.
    pub containers: BTreeSet<String>,
    /// Entries under our name that `setup` found and that are the user's. They stay, without what was
    /// added to them.
    #[serde(default, alias = "completed")]
    pub users: BTreeSet<String>,
    /// The user's values that a forced `setup` replaced.
    #[serde(default)]
    pub replaced: BTreeMap<String, Replaced>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Replaced {
    /// As the file wrote it, to give it back byte for byte.
    pub old: String,
    pub new: Value,
}

/// Whether `key` is `parent` or lies in it.
pub fn within(key: &str, parent: &str) -> bool {
    key.strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Setting {
    fn adds(&self, parent: &str) -> bool {
        self.added.keys().any(|key| within(key, parent))
    }

    /// Drops what is known about `parent`.
    pub fn forget(&mut self, parent: &str) {
        self.added.retain(|key, _| !within(key, parent));
        self.replaced.retain(|key, _| !within(key, parent));
        self.users.remove(parent);
    }

    pub fn is_empty(&self) -> bool {
        !self.created && self.added.is_empty() && self.users.is_empty() && self.replaced.is_empty()
    }
}

/// Where a client keeps the registration.
pub fn registrations(relative: &str) -> &'static [&'static str] {
    if relative == crate::setup::CODEX {
        &["mcp_servers.hypercoop"]
    } else if relative == crate::setup::CLAUDE_SETTINGS {
        &[]
    } else if relative.starts_with(".config/opencode/") {
        &["mcp.servers.hypercoop", "mcp.hypercoop"]
    } else {
        &["mcpServers.hypercoop"]
    }
}

/// Whether the registration runs exactly what `setup` writes. Other keys in it do not matter.
fn runs_as_written(relative: &str, entry: &Value) -> bool {
    if relative.starts_with(".config/opencode/") {
        entry.get("command") == Some(&json!(["hypercoop", "mcp"]))
    } else {
        entry.get("command") == Some(&json!("hypercoop"))
            && entry.get("args") == Some(&json!(["mcp"]))
    }
}

/// Whether the registration is exactly what a release wrote. Codex adds the approvals of our tools to
/// it.
pub fn released(relative: &str, entry: &Value) -> bool {
    let mut entry = entry.clone();
    if relative == crate::setup::CODEX
        && let Some(entry) = entry.as_object_mut()
    {
        entry.remove("tools");
    }
    if relative.starts_with(".config/opencode/") {
        entry == json!({"type": "local", "command": ["hypercoop", "mcp"]})
    } else {
        entry == json!({"command": "hypercoop", "args": ["mcp"]})
    }
}

impl Record {
    /// True when `digest` is what Hypercoop wrote there, now or in an earlier release.
    pub fn owns(&self, relative: &str, digest: &str) -> bool {
        self.files
            .get(relative)
            .is_some_and(|known| known == digest)
            || shipped().any(|(path, known)| path == relative && known == digest)
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.settings.is_empty()
    }
}

/// `(path, digest)` of the global files of the releases before the record existed.
pub fn shipped() -> impl Iterator<Item = (&'static str, &'static str)> {
    SHIPPED
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .map(|(digest, path)| (path, digest))
}

/// SHA-256 with CRLF read as LF.
pub fn digest(content: &[u8]) -> String {
    let mut normalized = Vec::with_capacity(content.len());
    for (index, &byte) in content.iter().enumerate() {
        if byte != b'\r' || content.get(index + 1) != Some(&b'\n') {
            normalized.push(byte);
        }
    }
    Sha256::digest(normalized)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Digest of a managed block, whether or not it ends the file without a newline.
pub fn block_digest(block: &str) -> String {
    digest(format!("{}\n", block.trim_end_matches(['\r', '\n'])).as_bytes())
}

/// A missing or damaged record means that nothing is assumed to be ours.
pub fn load(home: &Path) -> Record {
    fs::read(home.join(RECORD))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes the record, or deletes it when nothing is left to remember.
pub fn save(home: &Path, record: &Record) -> Result<(), String> {
    let path = home.join(RECORD);
    let folder = path.parent().unwrap();
    let fail = |error: io::Error| format!("{}: {error}", path.display());
    if record.is_empty() {
        match fs::remove_file(&path) {
            Ok(()) => {
                // Fails, as intended, when the folder holds anything else.
                let _ = fs::remove_dir(folder);
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(fail(error)),
        }
    }
    private_folder(folder).map_err(fail)?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder).map_err(fail)?;
    serde_json::to_writer_pretty(&mut temporary, record)
        .map_err(io::Error::from)
        .and_then(|()| temporary.write_all(b"\n"))
        .map_err(fail)?;
    temporary
        .persist(&path)
        .map_err(|error| fail(error.error))?;
    Ok(())
}

/// Session credentials share these folders and require them to be private.
fn private_folder(folder: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    fs::create_dir_all(folder.parent().unwrap())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(folder) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

pub const BACKUPS: &str = ".config/hypercoop/backups";

/// Where the copy of a shared file from before Hypercoop's first change to it is kept.
pub fn copy_path(home: &Path, relative: &str) -> PathBuf {
    home.join(BACKUPS).join(relative.replace('/', "_"))
}

/// Keeps that copy, private to the user, unless there is one already or the file does not exist.
pub fn keep_copy(home: &Path, relative: &str) -> Result<(), String> {
    let path = copy_path(home, relative);
    let folder = path.parent().unwrap();
    let fail = |error: io::Error| format!("{}: {error}", path.display());
    if fs::symlink_metadata(&path).is_ok() {
        return Ok(());
    }
    let content = match fs::read(home.join(relative)) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(fail(error)),
    };
    private_folder(folder.parent().unwrap())
        .and_then(|()| private_folder(folder))
        .map_err(fail)?;
    // A temporary file is readable by its owner alone.
    let mut temporary = tempfile::NamedTempFile::new_in(folder).map_err(fail)?;
    temporary.write_all(&content).map_err(fail)?;
    temporary
        .persist_noclobber(&path)
        .map_err(|error| fail(error.error))?;
    Ok(())
}

/// The key under which `path`, a file below `home`, is recorded.
pub fn relative(home: &Path, path: &Path) -> String {
    let path = path.strip_prefix(home).unwrap_or(path);
    path.to_string_lossy().replace('\\', "/")
}

/// A TOML, JSON or JSONC configuration as one value. `None` when it does not parse.
pub fn config_value(relative: &str, text: &str) -> Option<Value> {
    if relative.ends_with(".toml") {
        toml::from_str(text).ok()
    } else {
        crate::setup::parse_jsonc(Path::new(relative), Some(text)).ok()
    }
}

pub fn lookup<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.')
        .try_fold(value, |value, part| value.as_object()?.get(part))
}

impl Record {
    /// Why the registration `entry` at `key` is the user's, `None` when it is ours. Nothing else decides
    /// this, for `setup` and `uninstall` alike.
    pub fn users(&self, relative: &str, key: &str, entry: &Value) -> Option<&'static str> {
        match self.settings.get(relative) {
            Some(setting) if setting.users.contains(key) => {
                Some("it was there before setup; only what setup changed is undone")
            }
            Some(setting) if setting.adds(key) => {
                (!runs_as_written(relative, entry)).then_some("it is not as setup wrote it")
            }
            // Setup added the rest of the file and found this.
            Some(setting) if !setting.added.is_empty() => Some("setup did not add it"),
            // No word about it is no proof, except for what a release without a record wrote.
            _ => (!released(relative, entry)).then_some("it is not exactly what setup writes"),
        }
    }

    /// Notes what `setup` found, and which of the changed `keys` it added or replaced.
    pub fn note_setup(
        &mut self,
        relative: &str,
        before: Option<&str>,
        after: &str,
        keys: &[String],
    ) {
        let old = before
            .and_then(|text| config_value(relative, text))
            .unwrap_or_else(|| json!({}));
        let Some(new) = config_value(relative, after) else {
            return;
        };
        let mut entry = self.settings.get(relative).cloned().unwrap_or_default();
        if before.is_none() {
            entry = Setting {
                created: true,
                ..Setting::default()
            };
        } else if entry.added.is_empty() && entry.replaced.is_empty() && !entry.created {
            entry.before = before.map(|text| digest(text.as_bytes()));
            entry.containers.clear();
        }
        let registrations = registrations(relative);
        for &registration in registrations {
            let Some(found) = lookup(&old, registration) else {
                entry.forget(registration);
                continue;
            };
            let changed = keys.iter().any(|key| within(key, registration));
            // One that we added and the user changed becomes theirs once setup changes it again.
            if self.users(relative, registration, found).is_some()
                && !entry.users.contains(registration)
                && (changed || !entry.adds(registration))
            {
                entry.added.retain(|key, _| !within(key, registration));
                entry.users.insert(registration.into());
            }
        }
        for key in keys {
            // The value that was there, or one that stood where a group has to be.
            let taken = key
                .match_indices('.')
                .map(|(dot, _)| &key[..dot])
                .chain([key.as_str()])
                .find(|part| {
                    lookup(&old, part).is_some_and(|value| {
                        if key == "instructions" {
                            !value.is_array()
                        } else {
                            part == key || !value.is_object()
                        }
                    })
                });
            if let Some(taken) = taken {
                let path: Vec<_> = taken.split('.').collect();
                let toml = relative.ends_with(".toml");
                let written = before.and_then(|text| crate::edit::written(text, &path, toml));
                if let (Some(old), Some(new)) = (written, lookup(&new, taken)) {
                    let new = new.clone();
                    // A larger value that was replaced before has been changed since, so it is theirs.
                    entry.replaced.retain(|known, _| !within(taken, known));
                    entry.replaced.insert(taken.into(), Replaced { old, new });
                }
                if taken == key || registrations.iter().any(|parent| within(taken, parent)) {
                    entry.added.remove(key);
                    continue;
                }
            } else {
                entry.replaced.remove(key);
            }
            if key == "instructions" {
                let had = lookup(&old, key).and_then(Value::as_array);
                let added = lookup(&new, key)
                    .and_then(Value::as_array)
                    .and_then(|list| {
                        list.iter()
                            .find(|item| !had.is_some_and(|had| had.contains(item)))
                    });
                if let Some(item) = added {
                    entry.added.insert(key.clone(), item.clone());
                }
                if had.is_none() {
                    entry.containers.insert(key.clone());
                }
            } else if lookup(&old, key).is_none()
                && let Some(value) = lookup(&new, key)
            {
                entry.added.insert(key.clone(), value.clone());
            }
            for (dot, _) in key.match_indices('.') {
                if lookup(&old, &key[..dot]).is_none()
                    || (relative.ends_with(".toml")
                        && before.is_some_and(|text| crate::edit::toml_implicit(text, &key[..dot])))
                {
                    entry.containers.insert(key[..dot].into());
                }
            }
        }
        if entry.is_empty() {
            self.settings.remove(relative);
        } else {
            self.settings.insert(relative.into(), entry);
        }
    }
}
