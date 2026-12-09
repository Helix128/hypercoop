use super::{Blueprint, markdown, tool_access};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Profile<'a> {
    name: &'a str,
    description: &'a str,
    tools: Vec<&'static str>,
    main_agent: bool,
    subagent: bool,
    command_execution_policy: &'static str,
}

pub fn agent(bp: &Blueprint<'_>) -> Result<(String, String), String> {
    let (name, description, writes, tests) = tool_access(bp);
    let mut tools = vec!["read_file"];
    if writes {
        tools.extend(["edit_file", "write_file"]);
    }
    if tests {
        tools.push("run_command");
    }
    let header = Profile {
        name,
        description,
        tools,
        main_agent: false,
        subagent: true,
        command_execution_policy: if tests { "sandbox" } else { "off" },
    };
    Ok((
        format!(".agents/agents/{name}/agent.md"),
        markdown(&header, bp.body)?,
    ))
}
