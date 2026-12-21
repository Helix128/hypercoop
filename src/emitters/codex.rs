use super::Blueprint;
use hypercoop::blueprints::{Metadata, SourceAccess, TestExecution};
use hypercoop::config::Config;
use serde::Serialize;

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    sandbox_mode: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_reasoning_effort: Option<&'a str>,
    developer_instructions: &'a str,
}

pub fn agent(bp: &Blueprint<'_>, config: &Config) -> Result<(String, String), String> {
    let Metadata::Agent {
        id,
        description,
        source_access,
        test_execution,
        ..
    } = &bp.metadata
    else {
        unreachable!()
    };
    let sandbox_mode = match (source_access, test_execution) {
        (SourceAccess::ReadOnly, TestExecution::None) => "read-only",
        _ => "workspace-write",
    };
    // Codex applies this file over the spawn request, so only a configured role sets either value.
    let setting = config.role_setting(id, "codex");
    let profile = Profile {
        name: id,
        description,
        sandbox_mode,
        model: setting.and_then(|s| s.model.as_deref()),
        model_reasoning_effort: setting.and_then(|s| s.effort).map(|e| e.as_str()),
        developer_instructions: bp.body,
    };
    let content = toml::to_string(&profile).map_err(|err| err.to_string())?;
    Ok((format!(".codex/agents/{id}.toml"), content))
}
