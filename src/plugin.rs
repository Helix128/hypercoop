//! Claude Code's skills-directory plugin: a folder of Hypercoop's own that registers the MCP server.

use std::{
    fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{init, installed};

pub const DIR: &str = ".claude/skills/hypercoop";
pub const ID: &str = "hypercoop@skills-dir";
/// In the order they are removed. Writing goes the other way, so `plugin.json`, which makes the
/// folder a plugin, is there last and gone first.
pub const FILES: [(&str, &str); 2] = [
    (
        ".claude/skills/hypercoop/.claude-plugin/plugin.json",
        "{\n  \"name\": \"hypercoop\",\n  \"description\": \"Hypercoop MCP server\"\n}\n",
    ),
    (
        ".claude/skills/hypercoop/.mcp.json",
        "{\n  \"mcpServers\": {\n    \"hypercoop\": {\n      \"command\": \"hypercoop\",\n      \"args\": [\"mcp\"]\n    }\n  }\n}\n",
    ),
];
const WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
pub enum Listed {
    /// `claude` could not be run, or did not answer in time.
    Unknown,
    No,
    Yes {
        enabled: bool,
    },
}

/// What `claude plugin list --json` says about the folder.
pub fn probe() -> Listed {
    ask("claude", WAIT)
}

fn spawn(program: &str, output: &fs::File) -> io::Result<Child> {
    Command::new(program)
        .args(["plugin", "list", "--json"])
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
}

fn ask(program: &str, wait: Duration) -> Listed {
    // A file, not a pipe: a long list would block the child while we wait for it.
    let Ok(mut output) = tempfile::tempfile() else {
        return Listed::Unknown;
    };
    let child = spawn(program, &output);
    #[cfg(windows)]
    let child = child.or_else(|_| spawn(&format!("{program}.cmd"), &output));
    let Ok(mut child) = child else {
        return Listed::Unknown;
    };
    let deadline = Instant::now() + wait;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Listed::Unknown;
            }
        }
    };
    let mut text = String::new();
    if !status.success() || output.rewind().is_err() || output.read_to_string(&mut text).is_err() {
        return Listed::No;
    }
    listed(&text)
}

fn listed(text: &str) -> Listed {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Listed::No;
    };
    let entries = value.get("installed").unwrap_or(&value).as_array();
    let Some(entry) = entries
        .into_iter()
        .flatten()
        .find(|entry| entry["id"] == ID || entry["name"] == ID)
    else {
        return Listed::No;
    };
    let disabled = entry["enabled"] == false
        || ["state", "status"]
            .iter()
            .any(|key| entry[*key] == "disabled");
    Listed::Yes { enabled: !disabled }
}

/// Whether what is at `relative` is what Hypercoop wrote there.
fn wrote(home: &Path, relative: &str, content: &str, record: &installed::Record) -> bool {
    fs::read(home.join(relative)).is_ok_and(|bytes| {
        let digest = installed::digest(&bytes);
        digest == installed::digest(content.as_bytes()) || record.owns(relative, &digest)
    })
}

/// Whether `relative`, or a folder on the way to it, is a link.
fn linked(home: &Path, relative: &str) -> bool {
    init::checked_relative_parents(home, Path::new(relative)).is_err()
        || fs::symlink_metadata(home.join(relative)).is_ok_and(|entry| init::is_link(&entry))
}

/// Fails for a folder or link of that name that is not ours, which is left alone.
pub fn refuse_foreign(home: &Path) -> Result<(), String> {
    let folder = home.join(DIR);
    let fail = |path: &Path| {
        format!(
            "{}: this is not Hypercoop's folder, so it is left alone; move it and run setup again",
            path.display()
        )
    };
    for relative in [DIR].into_iter().chain(FILES.map(|(path, _)| path)) {
        if linked(home, relative) {
            return Err(fail(&home.join(relative)));
        }
    }
    let record = installed::load(home);
    let ours = FILES.iter().any(|(path, content)| {
        record.files.contains_key(*path) || wrote(home, path, content, &record)
    });
    match fs::symlink_metadata(&folder) {
        Ok(entry) if !entry.is_dir() => Err(fail(&folder)),
        Ok(_) if !ours && fs::read_dir(&folder).is_ok_and(|mut all| all.next().is_some()) => {
            Err(fail(&folder))
        }
        _ => Ok(()),
    }
}

/// The folder makes Claude Code register the server.
pub fn in_place(home: &Path) -> bool {
    let record = installed::load(home);
    FILES.iter().all(|(path, content)| {
        home.join(path).is_file()
            && (record.files.contains_key(*path) || wrote(home, path, content, &record))
    })
}

/// Fails when the folder could not be written, before anything else is changed.
pub fn check_writable(home: &Path) -> Result<(), String> {
    let manifest = home.join(FILES[0].0);
    // Trying in the deepest folder that exists is the only check that holds on every platform.
    let Some(folder) = manifest.ancestors().skip(1).find(|folder| folder.exists()) else {
        return Ok(());
    };
    tempfile::NamedTempFile::new_in(folder)
        .map(drop)
        .map_err(|error| format!("{}: {error}", folder.display()))
}

/// Writes the files that are missing or that we may replace. Edited ones stay unless `force`, and are
/// returned.
pub fn write(home: &Path, force: bool) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let mut record = installed::load(home);
    let (mut written, mut kept) = (Vec::new(), Vec::new());
    for (relative, content) in FILES.iter().rev() {
        let path = home.join(relative);
        let fail = |error: io::Error| format!("{}: {error}", path.display());
        let exists = path.is_file();
        if exists {
            let current = fs::read(&path).map_err(fail)?;
            if installed::digest(&current) == installed::digest(content.as_bytes()) {
                record
                    .files
                    .insert((*relative).into(), installed::digest(&current));
                continue;
            }
            if !force && !wrote(home, relative, content, &record) {
                kept.push(path);
                continue;
            }
        }
        fs::create_dir_all(path.parent().unwrap()).map_err(fail)?;
        fs::write(&path, content).map_err(fail)?;
        record
            .files
            .insert((*relative).into(), installed::digest(content.as_bytes()));
        written.push(path);
    }
    installed::save(home, &record)?;
    Ok((written, kept))
}

/// Deletes the files we wrote and the folders that leaves empty. Edited ones stay unless `force`, and
/// are returned. Nothing is reached through a link.
pub fn remove(home: &Path, force: bool) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let mut record = installed::load(home);
    let (mut removed, mut kept) = (Vec::new(), Vec::new());
    if linked(home, DIR) {
        return Ok((removed, kept));
    }
    for (relative, content) in FILES {
        if linked(home, relative) {
            continue;
        }
        let path = home.join(relative);
        if !path.is_file() {
            record.files.remove(relative);
            continue;
        }
        let ours = wrote(home, relative, content, &record)
            || (force && record.files.contains_key(relative));
        if !ours {
            // A file that we never wrote is not ours to name either.
            if record.files.contains_key(relative) {
                kept.push(path);
            }
            continue;
        }
        fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        record.files.remove(relative);
        removed.push(path);
    }
    for folder in [".claude-plugin", ""] {
        let folder = Path::new(DIR).join(folder);
        if init::checked_relative_parents(home, &folder).is_ok() {
            // Fails, as intended, when the folder holds anything else.
            let _ = fs::remove_dir(home.join(folder));
        }
    }
    installed::save(home, &record)?;
    Ok((removed, kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_by_id_or_name_with_its_state() {
        let on = Listed::Yes { enabled: true };
        let off = Listed::Yes { enabled: false };
        for (text, expected) in [
            (r#"[{"id":"hypercoop@skills-dir","enabled":true}]"#, &on),
            (r#"[{"name":"hypercoop@skills-dir"}]"#, &on),
            (
                r#"{"installed":[{"id":"hypercoop@skills-dir","enabled":false}]}"#,
                &off,
            ),
            (
                r#"[{"id":"hypercoop@skills-dir","status":"disabled"}]"#,
                &off,
            ),
            (r#"[{"id":"hypercoop@market","enabled":true}]"#, &Listed::No),
            ("No plugins installed.", &Listed::No),
        ] {
            assert_eq!(listed(text), *expected, "{text}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_claude_that_cannot_run_or_answer_is_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path.display().to_string()
        };
        let wait = Duration::from_millis(200);
        assert_eq!(ask("/nonexistent/claude", wait), Listed::Unknown);
        let slow = script("slow", "exec /bin/sleep 5");
        assert_eq!(ask(&slow, wait), Listed::Unknown);
        let old = script("old", "exit 1");
        // "Text file busy" shows up as unknown while another test thread forks.
        let wait = Duration::from_secs(5);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(ask(&old, wait), Listed::No);
    }
}
