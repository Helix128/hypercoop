use super::Blueprint;
use hypercoop::blueprints::{Metadata, Reasoning, SourceAccess, TestExecution};
use hypercoop::config::Config;
use serde::Serialize;

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    sandbox_mode: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    model_reasoning_effort: &'a str,
    developer_instructions: &'a str,
}

pub fn agent(bp: &Blueprint<'_>, config: &Config) -> Result<(String, String), String> {
    let Metadata::Agent {
        id,
        description,
        source_access,
        test_execution,
        reasoning,
        ..
    } = &bp.metadata
    else {
        unreachable!()
    };
    let sandbox_mode = match (source_access, test_execution) {
        (SourceAccess::ReadOnly, TestExecution::None) => "read-only",
        _ => "workspace-write",
    };
    let setting = config.role_setting(id, "codex");
    let profile = Profile {
        name: id,
        description,
        sandbox_mode,
        model: setting.and_then(|s| s.model.as_deref()),
        model_reasoning_effort: match (setting.and_then(|s| s.effort), reasoning) {
            (Some(effort), _) => effort.as_str(),
            (None, Reasoning::Medium) => "medium",
            (None, Reasoning::High) => "high",
        },
        developer_instructions: bp.body,
    };
    let content = toml::to_string(&profile).map_err(|err| err.to_string())?;
    Ok((format!(".codex/agents/{id}.toml"), content))
}
