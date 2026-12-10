use super::{Blueprint, markdown, tool_access, web_access};
use serde::Serialize;

#[derive(Serialize)]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    tools: String,
}

pub fn agent(bp: &Blueprint<'_>) -> Result<(String, String), String> {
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
    let header = Profile {
        name,
        description,
        tools: tools.join(", "),
    };
    Ok((
        format!(".claude/agents/{name}.md"),
        markdown(&header, bp.body)?,
    ))
}
