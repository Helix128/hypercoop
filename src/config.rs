use std::{
    fs::{self, Metadata},
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

pub const CONFIG_PATH: &str = ".hypercoop/config.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowMode {
    Auto,
    Strict,
}

impl WorkflowMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Strict => "strict",
        }
    }
}

impl std::fmt::Display for WorkflowMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchPriority {
    #[default]
    Balanced,
    Time,
    Quota,
}

impl DispatchPriority {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "balanced" => Some(Self::Balanced),
            "time" => Some(Self::Time),
            "quota" => Some(Self::Quota),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Time => "time",
            Self::Quota => "quota",
        }
    }
}

impl std::fmt::Display for DispatchPriority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

const fn default_impl_max_parallel() -> usize {
    4
}

const fn default_research_max_parallel() -> usize {
    12
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub mode: WorkflowMode,
    pub max_parallel: usize,
    pub max_qa_retries: u32,
    pub worktree_dir: String,
    #[serde(default = "default_impl_max_parallel")]
    pub impl_max_parallel: usize,
    #[serde(default = "default_research_max_parallel")]
    pub research_max_parallel: usize,
    #[serde(default)]
    pub dispatch_priority: DispatchPriority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_concurrency_limit: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration_test_cmd: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: 1,
            mode: WorkflowMode::Auto,
            max_parallel: 6,
            max_qa_retries: 3,
            worktree_dir: ".hypercoop/worktrees".to_owned(),
            impl_max_parallel: default_impl_max_parallel(),
            research_max_parallel: default_research_max_parallel(),
            dispatch_priority: DispatchPriority::Balanced,
            client_concurrency_limit: None,
            integration_test_cmd: None,
        }
    }
}

pub fn load(root: &Path) -> Result<Config, String> {
    checked_relative_parents(root, Path::new(CONFIG_PATH))?;
    let path = root.join(CONFIG_PATH);
    match fs::symlink_metadata(&path) {
        Ok(entry) => {
            if !entry.is_file() || is_link(&entry) {
                return Err(format!("{CONFIG_PATH}: config file must be a regular file"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(err) => return Err(format!("{CONFIG_PATH}: {err}")),
    }

    let source = fs::read_to_string(&path).map_err(|err| format!("{CONFIG_PATH}: {err}"))?;
    let config: Config = toml::from_str(&source).map_err(|err| format!("{CONFIG_PATH}: {err}"))?;
    validate_config(&config)?;
    Ok(config)
}

pub fn render_default(mode: WorkflowMode) -> String {
    format!(
        "# Hypercoop workflow configuration\n\
         schema_version = 1\n\
         # Workflow mode: \"auto\" (default parallel execution) or \"strict\" (manual approval required)\n\
         mode = \"{mode}\"\n\
         # Maximum number of independent tasks executed in parallel (legacy ceiling)\n\
         max_parallel = 6\n\
         # Maximum number of QA retries per task\n\
         max_qa_retries = 3\n\
         # Directory for isolated task worktrees (relative to project root)\n\
         worktree_dir = \".hypercoop/worktrees\"\n\
         # Conservative cap for disjoint implementation waves (1..=4)\n\
         impl_max_parallel = 4\n\
         # Configurable cap for clean-context research/read-only waves (1..=16)\n\
         research_max_parallel = 12\n\
         # Adaptive dispatch priority: \"balanced\" | \"time\" | \"quota\"\n\
         dispatch_priority = \"balanced\"\n\
         # Optional active client concurrency limit (>= 1)\n\
         # client_concurrency_limit = 8\n\
         # Optional integration gate test command run before merging to main\n\
         # integration_test_cmd = \"cargo test\"\n"
    )
}

pub fn save(root: &Path, config: &Config) -> Result<(), String> {
    validate_config(config)?;
    let relative = Path::new(CONFIG_PATH);
    checked_relative_parents(root, relative)?;
    let path = root.join(relative);
    match fs::symlink_metadata(&path) {
        Ok(entry) if !entry.is_file() || is_link(&entry) => {
            return Err(format!("{CONFIG_PATH}: config file must be a regular file"));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{CONFIG_PATH}: {err}")),
    }

    let body = toml::to_string(config).map_err(|err| format!("{CONFIG_PATH}: {err}"))?;
    let parent = path.parent().expect("CONFIG_PATH has a parent directory");
    fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    let mut temp =
        tempfile::NamedTempFile::new_in(parent).map_err(|err| format!("{CONFIG_PATH}: {err}"))?;
    temp.write_all(body.as_bytes())
        .map_err(|err| format!("{CONFIG_PATH}: {err}"))?;
    temp.persist(&path)
        .map_err(|err| format!("{CONFIG_PATH}: {}", err.error))?;
    Ok(())
}

fn validate_config(config: &Config) -> Result<(), String> {
    if config.schema_version != 1 {
        return Err(format!(
            "{CONFIG_PATH}: unsupported schema_version {}; expected 1",
            config.schema_version
        ));
    }
    if config.max_parallel == 0 {
        return Err(format!(
            "{CONFIG_PATH}: max_parallel must be greater than 0"
        ));
    }
    if config.max_qa_retries == 0 {
        return Err(format!(
            "{CONFIG_PATH}: max_qa_retries must be greater than 0"
        ));
    }
    if !(1..=4).contains(&config.impl_max_parallel) {
        return Err(format!(
            "{CONFIG_PATH}: impl_max_parallel must be between 1 and 4, got {}",
            config.impl_max_parallel
        ));
    }
    if !(1..=16).contains(&config.research_max_parallel) {
        return Err(format!(
            "{CONFIG_PATH}: research_max_parallel must be between 1 and 16, got {}",
            config.research_max_parallel
        ));
    }
    if config.client_concurrency_limit == Some(0) {
        return Err(format!(
            "{CONFIG_PATH}: client_concurrency_limit must be at least 1"
        ));
    }
    if let Some(cmd) = &config.integration_test_cmd
        && cmd.trim().is_empty()
    {
        return Err(format!(
            "{CONFIG_PATH}: integration_test_cmd must not be empty"
        ));
    }
    validate_worktree_dir(&config.worktree_dir)?;
    Ok(())
}

fn validate_worktree_dir(value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "{CONFIG_PATH}: worktree_dir must be a non-empty relative path"
        ));
    }
    let normalized = trimmed.replace('\\', "/");
    if is_absolute_or_drive(&normalized) {
        return Err(format!(
            "{CONFIG_PATH}: worktree_dir must be a relative path, got '{value}'"
        ));
    }
    if normalized.split('/').any(|segment| segment == "..") {
        return Err(format!(
            "{CONFIG_PATH}: worktree_dir must not contain '..', got '{value}'"
        ));
    }
    Ok(())
}

fn is_absolute_or_drive(path: &str) -> bool {
    if path.starts_with('/') {
        return true;
    }
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_link(entry: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        entry.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    entry.file_type().is_symlink()
}

fn checked_relative_parents(root: &Path, relative: &Path) -> Result<(), String> {
    let Some(rel_parent) = relative.parent() else {
        return Ok(());
    };
    let mut current = root.to_path_buf();
    for component in rel_parent.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(entry) if !entry.is_dir() || is_link(&entry) => {
                return Err(format!(
                    "{}: parent path must be a real directory",
                    current.display()
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(format!("{}: {err}", current.display())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_mode_roundtrip_and_display() {
        assert_eq!(WorkflowMode::parse("auto"), Some(WorkflowMode::Auto));
        assert_eq!(WorkflowMode::parse("strict"), Some(WorkflowMode::Strict));
        assert_eq!(WorkflowMode::parse("Auto"), None);
        assert_eq!(WorkflowMode::parse(""), None);
        assert_eq!(WorkflowMode::Auto.as_str(), "auto");
        assert_eq!(WorkflowMode::Strict.as_str(), "strict");
        assert_eq!(WorkflowMode::Auto.to_string(), "auto");
        assert_eq!(WorkflowMode::Strict.to_string(), "strict");
    }

    #[test]
    fn default_config_and_render_default_roundtrip() {
        let defaults = Config::default();
        assert_eq!(defaults.schema_version, 1);
        assert_eq!(defaults.mode, WorkflowMode::Auto);
        assert_eq!(defaults.max_parallel, 6);
        assert_eq!(defaults.max_qa_retries, 3);
        assert_eq!(defaults.worktree_dir, ".hypercoop/worktrees");

        for mode in [WorkflowMode::Auto, WorkflowMode::Strict] {
            let rendered = render_default(mode);
            let parsed: Config = toml::from_str(&rendered).unwrap();
            assert_eq!(
                parsed,
                Config {
                    mode,
                    ..Config::default()
                }
            );
        }
    }

    #[test]
    fn load_returns_default_when_missing_and_saves_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()).unwrap(), Config::default());

        let custom = Config {
            schema_version: 1,
            mode: WorkflowMode::Strict,
            max_parallel: 3,
            max_qa_retries: 5,
            worktree_dir: ".hc/trees".to_owned(),
            impl_max_parallel: 2,
            research_max_parallel: 16,
            dispatch_priority: DispatchPriority::Time,
            client_concurrency_limit: Some(8),
            integration_test_cmd: Some("cargo test".to_owned()),
        };
        save(dir.path(), &custom).unwrap();
        assert_eq!(load(dir.path()).unwrap(), custom);
    }

    #[test]
    fn load_preserves_legacy_v1_toml_with_new_defaults() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
        fs::write(
            dir.path().join(CONFIG_PATH),
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
        )
        .unwrap();
        let loaded = load(dir.path()).unwrap();
        assert_eq!(loaded, Config::default());
    }

    #[test]
    fn load_rejects_invalid_values_and_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
        let path = dir.path().join(CONFIG_PATH);

        for invalid in [
            "schema_version = 2\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 0\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 0\nworktree_dir = \".hypercoop/worktrees\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \"\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \"/tmp/wt\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \"C:\\\\wt\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \"../wt\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \"a/../b\"\n",
            "schema_version = 1\nmode = \"auto\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\nextra = true\n",
            "schema_version = 1\nmode = \"invalid\"\nmax_parallel = 6\nmax_qa_retries = 3\nworktree_dir = \".hypercoop/worktrees\"\n",
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(load(dir.path()).is_err(), "expected error for:\n{invalid}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn load_and_save_reject_symlinks() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real.toml");
        fs::write(&target, render_default(WorkflowMode::Auto)).unwrap();
        fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
        symlink(&target, dir.path().join(CONFIG_PATH)).unwrap();

        assert!(load(dir.path()).is_err());
        assert!(save(dir.path(), &Config::default()).is_err());

        let dir_parent = tempfile::tempdir().unwrap();
        let real_dir = dir_parent.path().join("real_dir");
        fs::create_dir_all(&real_dir).unwrap();
        symlink(&real_dir, dir_parent.path().join(".hypercoop")).unwrap();
        assert!(save(dir_parent.path(), &Config::default()).is_err());
        assert!(load(dir_parent.path()).is_err());
    }
}
