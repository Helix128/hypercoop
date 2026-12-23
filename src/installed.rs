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

#[derive(Debug, Default, Serialize, Deserialize)]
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

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Setting {
    /// `setup` created the file.
    pub created: bool,
    /// Digest of the file before the first change, to give it back byte for byte.
    pub before: Option<String>,
    pub added: BTreeMap<String, Value>,
    /// Tables, objects and lists that did not exist either.
    pub containers: BTreeSet<String>,
    /// Entries under our name that the user already had and a forced `setup` completed. They stay,
    /// without what was added.
    #[serde(default)]
    pub completed: BTreeSet<String>,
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
    /// Notes which of the changed `keys` did not exist before.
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
        let entry = self.settings.entry(relative.into()).or_default();
        if before.is_none() || (entry.added.is_empty() && !entry.created) {
            *entry = Setting {
                created: before.is_none(),
                before: before.map(|text| digest(text.as_bytes())),
                ..Setting::default()
            };
        }
        for key in keys {
            if let Some((parent, _)) = key.rsplit_once('.')
                && parent.ends_with(".hypercoop")
                && lookup(&old, parent).is_some()
                && !entry.added.keys().any(|added| added.starts_with(parent))
            {
                entry.completed.insert(parent.into());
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
        if entry.added.is_empty() && !entry.created {
            self.settings.remove(relative);
        }
    }
}
