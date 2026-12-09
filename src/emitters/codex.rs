use super::Blueprint;
use hypercoop::blueprints::{Metadata, Reasoning, SourceAccess, TestExecution};
use serde::Serialize;

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    sandbox_mode: &'a str,
    model_reasoning_effort: &'a str,
    developer_instructions: &'a str,
}

pub fn agent(bp: &Blueprint<'_>) -> Result<(String, String), String> {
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
    let profile = Profile {
        name: id,
        description,
        sandbox_mode,
        model_reasoning_effort: match reasoning {
            Reasoning::Medium => "medium",
            Reasoning::High => "high",
        },
        developer_instructions: bp.body,
    };
    let content = toml::to_string(&profile).map_err(|err| err.to_string())?;
    Ok((format!(".codex/agents/{id}.toml"), content))
}
