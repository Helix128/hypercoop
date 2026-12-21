use super::{Blueprint, markdown, tool_access, web_access};
use hypercoop::config::Config;
use serde::Serialize;

#[derive(Serialize)]
struct Rule {
    action: &'static str,
    resource: &'static str,
    effect: &'static str,
}

#[derive(Serialize)]
struct Profile<'a> {
    description: &'a str,
    mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    permissions: Vec<Rule>,
}

pub fn agent(bp: &Blueprint<'_>, config: &Config) -> Result<(String, String), String> {
    let (name, description, writes, tests) = tool_access(bp);
    let rule = |action, resource, effect| Rule {
        action,
        resource,
        effect,
    };
    let mut permissions = vec![rule("subagent", "*", "deny")];
    if !writes {
        permissions.push(rule("edit", "*", "deny"));
    } else if !tests {
        permissions.push(rule("edit", "*", "deny"));
        permissions.push(rule("edit", ".hypercoop/artifacts/*", "allow"));
        // OpenCode matches edit resources relative to the session location, with `*`
        // spanning `/`; sessions started in a parent directory see the artifact path
        // as `hypercoop/.hypercoop/artifacts/<TASK>.md`.
        permissions.push(rule("edit", "*/.hypercoop/artifacts/*", "allow"));
    }
    if !tests {
        permissions.push(rule("shell", "*", "deny"));
    }
    if !web_access(bp) {
        permissions.push(rule("webfetch", "*", "deny"));
        permissions.push(rule("websearch", "*", "deny"));
    }
    let setting = config.effective_role_setting(name, "opencode");
    let model = setting.as_ref().and_then(|s| {
        let model = s.model.as_deref()?;
        Some(match s.effort {
            Some(effort) => format!("{model}#{}", effort.as_str()),
            None => model.to_owned(),
        })
    });
    let header = Profile {
        description,
        mode: "subagent",
        model,
        permissions,
    };
    Ok((
        format!(".opencode/agents/{name}.md"),
        markdown(&header, bp.body)?,
    ))
}
