use std::{
    collections::BTreeMap,
    fs::{self, Metadata},
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::blueprints;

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

const fn default_true() -> bool {
    true
}

/// `[dashboard]` settings for the shared-session dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DashboardConfig {
    /// Open the signed-in dashboard when `hypercoop mcp` starts in a linked project.
    #[serde(default = "default_true")]
    pub auto_open: bool,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self { auto_open: true }
    }
}

impl DashboardConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

const fn default_impl_max_parallel() -> usize {
    3
}

const fn default_research_max_parallel() -> usize {
    12
}

/// Reasoning effort accepted by the native Claude and Codex profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

/// Optional model and effort for one role on one client. Shape is validated, not availability.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSetting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

/// Per-client settings for one role (`[roles.<id>.claude]`, `[roles.<id>.codex]`, `[roles.<id>.opencode]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleClients {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude: Option<RoleSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<RoleSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opencode: Option<RoleSetting>,
}

/// Starting model and effort for `role` on `client` ("claude" or "opencode") when the project sets
/// none. Both clients let a spawn request override them.
fn default_role_setting(role: &str, client: &str) -> Option<RoleSetting> {
    let (tier, effort) = match role {
        "architect" => ("opus", Effort::Medium),
        "qa-auditor" | "worker" | "product-analyst" => ("sonnet", Effort::Medium),
        "researcher" => ("haiku", Effort::Medium),
        _ => return None,
    };
    let model = match client {
        "claude" => tier.to_owned(),
        "opencode" => match tier {
            "haiku" => "anthropic/claude-haiku-5-5".to_owned(),
            _ => format!("anthropic/claude-{tier}-5-6"),
        },
        _ => return None,
    };
    Some(RoleSetting {
        model: Some(model),
        effort: Some(effort),
    })
}

impl Config {
    /// Configured setting for a role, else the built-in default for Claude and OpenCode.
    pub fn effective_role_setting(&self, role: &str, client: &str) -> Option<RoleSetting> {
        self.role_setting(role, client)
            .cloned()
            .or_else(|| default_role_setting(role, client))
    }

    /// Configured setting for a role on `client` ("claude", "codex" or "opencode"); `None` when unset.
    pub fn role_setting(&self, role: &str, client: &str) -> Option<&RoleSetting> {
        let clients = self.roles.get(role)?;
        match client {
            "claude" => clients.claude.as_ref(),
            "codex" => clients.codex.as_ref(),
            "opencode" => clients.opencode.as_ref(),
            _ => None,
        }
    }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub roles: BTreeMap<String, RoleClients>,
    #[serde(default, skip_serializing_if = "DashboardConfig::is_default")]
    pub dashboard: DashboardConfig,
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
            roles: BTreeMap::new(),
            dashboard: DashboardConfig::default(),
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
         impl_max_parallel = 3\n\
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
    validate_roles(&config.roles)
}

fn agent_ids() -> Vec<String> {
    blueprints::EMBEDDED
        .iter()
        .filter_map(|(path, source)| blueprints::parse(path, source).ok())
        .filter_map(|bp| match bp.metadata {
            blueprints::Metadata::Agent { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

fn validate_roles(roles: &BTreeMap<String, RoleClients>) -> Result<(), String> {
    if roles.is_empty() {
        return Ok(());
    }
    let known = agent_ids();
    for (id, clients) in roles {
        if !known.contains(id) {
            return Err(format!(
                "{CONFIG_PATH}: roles.{id}: unknown role; expected one of {}",
                known.join(", ")
            ));
        }
        for (client, setting) in [("claude", &clients.claude), ("codex", &clients.codex)] {
            let Some(model) = setting.as_ref().and_then(|s| s.model.as_deref()) else {
                continue;
            };
            let valid = (1..=64).contains(&model.len())
                && model
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
            if !valid {
                return Err(format!(
                    "{CONFIG_PATH}: roles.{id}.{client}.model must be 1-64 characters of ASCII letters, digits, '.', '-' or '_'"
                ));
            }
        }
        if let Some(model) = clients.opencode.as_ref().and_then(|s| s.model.as_deref())
            && !valid_opencode_model(model)
        {
            return Err(format!(
                "{CONFIG_PATH}: roles.{id}.opencode.model must be provider/model (at most 96 characters; non-empty '/'-separated segments of ASCII letters, digits, '.', '-', '_' or ':')"
            ));
        }
    }
    Ok(())
}

fn valid_opencode_model(model: &str) -> bool {
    model.len() <= 96
        && model.contains('/')
        && model.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
        })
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
            roles: BTreeMap::new(),
            dashboard: DashboardConfig { auto_open: false },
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

    fn load_str(source: &str) -> Result<Config, String> {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".hypercoop")).unwrap();
        fs::write(
            dir.path().join(CONFIG_PATH),
            format!("{}{source}", render_default(WorkflowMode::Auto)),
        )
        .unwrap();
        load(dir.path())
    }

    #[test]
    fn roles_load_roundtrip_and_stay_out_of_defaults() {
        assert!(!render_default(WorkflowMode::Auto).contains("[roles"));
        let config = load_str(
            "[roles.architect.claude]\nmodel = \"opus\"\neffort = \"medium\"\n[roles.researcher.codex]\neffort = \"low\"\n",
        )
        .unwrap();
        assert_eq!(
            config
                .role_setting("architect", "claude")
                .unwrap()
                .model
                .as_deref(),
            Some("opus")
        );
        assert_eq!(
            config.role_setting("researcher", "codex").unwrap().effort,
            Some(Effort::Low)
        );
        assert!(config.role_setting("worker", "claude").is_none());
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &config).unwrap();
        assert_eq!(load(dir.path()).unwrap(), config);
    }

    #[test]
    fn roles_reject_unknown_roles_clients_fields_and_values() {
        let cases = [
            ("[roles.designer.claude]\nmodel = \"opus\"\n", "designer"),
            ("[roles.worker.agy]\nmodel = \"x\"\n", "agy"),
            ("[roles.worker.claude]\ntemperature = 1\n", "temperature"),
            ("[roles.worker.claude]\neffort = \"ultra\"\n", "ultra"),
            ("[roles.worker.claude]\neffort = \"High\"\n", "High"),
            (
                "[roles.worker.claude]\nmodel = \"\"\n",
                "roles.worker.claude.model",
            ),
            (
                "[roles.worker.codex]\nmodel = \"has space\"\n",
                "roles.worker.codex.model",
            ),
            (
                "[roles.worker.codex]\nmodel = \"a/b\"\n",
                "roles.worker.codex.model",
            ),
            (
                "[roles.worker.codex]\nmodel = \"café\"\n",
                "roles.worker.codex.model",
            ),
        ];
        for (source, key) in cases {
            let err = load_str(source).unwrap_err();
            assert!(err.contains(key), "{source}: {err}");
        }
        let long = format!("[roles.worker.codex]\nmodel = \"{}\"\n", "a".repeat(65));
        assert!(load_str(&long).unwrap_err().contains("model"));
        let max = format!("[roles.worker.codex]\nmodel = \"{}\"\n", "a".repeat(64));
        load_str(&max).unwrap();
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            load_str(&format!("[roles.worker.codex]\neffort = \"{effort}\"\n")).unwrap();
        }
        load_str("[roles.worker.codex]\nmodel = \"gpt-6.2-sol_1\"\n").unwrap();
    }

    #[test]
    fn opencode_role_roundtrips_and_validates_model() {
        let config = load_str(
            "[roles.worker.opencode]\nmodel = \"openrouter/anthropic/claude-x\"\neffort = \"high\"\n",
        )
        .unwrap();
        let setting = config.role_setting("worker", "opencode").unwrap();
        assert_eq!(
            setting.model.as_deref(),
            Some("openrouter/anthropic/claude-x")
        );
        assert_eq!(setting.effort, Some(Effort::High));
        assert!(config.role_setting("worker", "claude").is_none());
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &config).unwrap();
        assert_eq!(load(dir.path()).unwrap(), config);
        for ok in [
            "anthropic/claude-sonnet-5-5",
            "openrouter/anthropic/claude-x",
            "ollama/qwen3:8b",
        ] {
            load_str(&format!("[roles.worker.opencode]\nmodel = \"{ok}\"\n")).unwrap();
        }
        let max = format!("a/{}", "b".repeat(94));
        load_str(&format!("[roles.worker.opencode]\nmodel = \"{max}\"\n")).unwrap();
        let too_long = format!("a/{}", "b".repeat(95));
        for bad in [
            "claude",
            "anthropic/",
            "/claude",
            "a//b",
            "anthropic/has space",
            "anthropic/café",
            too_long.as_str(),
        ] {
            let err =
                load_str(&format!("[roles.worker.opencode]\nmodel = \"{bad}\"\n")).unwrap_err();
            assert!(err.contains("roles.worker.opencode.model"), "{bad}: {err}");
        }
    }

    #[test]
    fn dashboard_auto_open_defaults_on_and_is_never_serialized_by_default() {
        assert!(Config::default().dashboard.auto_open);
        assert!(load_str("").unwrap().dashboard.auto_open);
        assert!(load_str("[dashboard]\n").unwrap().dashboard.auto_open);
        assert!(
            !load_str("[dashboard]\nauto_open = false\n")
                .unwrap()
                .dashboard
                .auto_open
        );
        assert!(load_str("[dashboard]\nauto_open = 1\n").is_err());
        assert!(load_str("[dashboard]\nopen = true\n").is_err());
        // The default template and a saved default config stay free of the table.
        assert!(!render_default(WorkflowMode::Auto).contains("dashboard"));
        assert!(
            !toml::to_string(&Config::default())
                .unwrap()
                .contains("dashboard")
        );
        let off = Config {
            dashboard: DashboardConfig { auto_open: false },
            ..Config::default()
        };
        assert!(
            toml::to_string(&off)
                .unwrap()
                .contains("[dashboard]\nauto_open = false")
        );
    }
}
