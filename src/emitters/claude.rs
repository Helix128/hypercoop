use super::{Blueprint, markdown, tool_access, web_access};
use hypercoop::config::Config;
use serde::Serialize;

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    tools: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'static str>,
}

pub fn agent(bp: &Blueprint<'_>, config: &Config) -> Result<(String, String), String> {
    let (name, description, writes, tests) = tool_access(bp);
    let mut tools = vec!["Read", "Grep", "Glob"];
    if writes {
        tools.extend(["Edit", "Write"]);
    }
    if tests {
        tools.push("Bash");
    }
    if web_access(bp) {
        tools.extend(["WebSearch", "WebFetch"]);
    }
    let setting = config.effective_role_setting(name, "claude");
    let header = Profile {
        name,
        description,
        tools: tools.join(", "),
        model: setting.as_ref().and_then(|s| s.model.as_deref()),
        effort: setting.as_ref().and_then(|s| s.effort).map(|e| e.as_str()),
    };
    Ok((
        format!(".claude/agents/{name}.md"),
        markdown(&header, bp.body)?,
    ))
}
