use serde::Deserialize;

use crate::Diagnostic;

pub const EMBEDDED: &[(&str, &str)] = &[
    (
        "rules/global.md",
        include_str!("../blueprints/rules/global.md"),
    ),
    (
        "rules/workflow.md",
        include_str!("../blueprints/rules/workflow.md"),
    ),
    (
        "skills/discovery.md",
        include_str!("../blueprints/skills/discovery.md"),
    ),
    (
        "skills/hypercoop-grill-me.md",
        include_str!("../blueprints/skills/hypercoop-grill-me.md"),
    ),
    (
        "skills/hypercoop-teamwork.md",
        include_str!("../blueprints/skills/hypercoop-teamwork.md"),
    ),
    (
        "skills/hypercoop-swarm.md",
        include_str!("../blueprints/skills/hypercoop-swarm.md"),
    ),
    (
        "agents/architect.md",
        include_str!("../blueprints/agents/architect.md"),
    ),
    (
        "agents/worker.md",
        include_str!("../blueprints/agents/worker.md"),
    ),
    (
        "agents/qa-auditor.md",
        include_str!("../blueprints/agents/qa-auditor.md"),
    ),
    (
        "agents/researcher.md",
        include_str!("../blueprints/agents/researcher.md"),
    ),
    (
        "agents/product-analyst.md",
        include_str!("../blueprints/agents/product-analyst.md"),
    ),
    ("docs/PRD.md", include_str!("../blueprints/docs/PRD.md")),
    (
        "docs/ARCHITECTURE.md",
        include_str!("../blueprints/docs/ARCHITECTURE.md"),
    ),
    ("docs/TASKS.md", include_str!("../blueprints/docs/TASKS.md")),
];

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Metadata {
    Rule {
        schema_version: u32,
        id: String,
        activation: Activation,
    },
    Skill {
        schema_version: u32,
        id: String,
        description: String,
        context: Context,
        writes: Vec<WriteScope>,
    },
    Agent {
        schema_version: u32,
        id: String,
        description: String,
        source_access: SourceAccess,
        test_execution: TestExecution,
        reasoning: Reasoning,
        #[serde(default)]
        web_access: bool,
    },
    Spec {
        schema_version: u32,
        id: String,
        required_sections: Vec<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    Always,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Context {
    Main,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WriteScope {
    Specs,
    Workflow,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceAccess {
    ReadOnly,
    ReadWrite,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestExecution {
    None,
    Workspace,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reasoning {
    Medium,
    High,
}

#[derive(Debug)]
pub struct Blueprint<'a> {
    pub metadata: Metadata,
    pub body: &'a str,
}

pub fn parse<'a>(file: &'a str, source: &'a str) -> Result<Blueprint<'a>, Diagnostic<'a>> {
    let error = |line, message: &str| Diagnostic {
        file,
        line,
        message: message.into(),
    };
    let mut lines = source.split_inclusive('\n');
    let opening = lines.next().filter(|line| line.trim_end() == "---");
    let Some(opening) = opening else {
        return Err(error(1, "missing opening frontmatter delimiter"));
    };
    let start = opening.len();
    let mut end = start;
    let mut line_number = 2;
    let body_start = loop {
        let line = lines
            .next()
            .ok_or_else(|| error(line_number, "missing closing frontmatter delimiter"))?;
        if line.trim_end() == "---" {
            break end + line.len();
        }
        end += line.len();
        line_number += 1;
    };
    let body = &source[body_start..];
    let metadata: Metadata =
        serde_saphyr::from_str(&source[start..end]).map_err(|err| error(2, &err.to_string()))?;
    let (directory, version, id) = match &metadata {
        Metadata::Rule {
            schema_version, id, ..
        } => ("rules", schema_version, id),
        Metadata::Skill {
            schema_version,
            id,
            description,
            writes,
            ..
        } => {
            let scope = match id.as_str() {
                "hypercoop-teamwork" | "hypercoop-swarm" => WriteScope::Workflow,
                _ => WriteScope::Specs,
            };
            if description.trim().is_empty() || writes != &[scope] {
                return Err(error(
                    2,
                    "the skill requires a description and its declared write scope",
                ));
            }
            ("skills", schema_version, id)
        }
        Metadata::Agent {
            schema_version,
            id,
            description,
            ..
        } => {
            if description.trim().is_empty() {
                return Err(error(2, "the agent requires a description"));
            }
            ("agents", schema_version, id)
        }
        Metadata::Spec {
            schema_version,
            id,
            required_sections,
        } => {
            let headings = body.lines().filter_map(|line| line.strip_prefix("## "));
            if required_sections.is_empty()
                || required_sections
                    .iter()
                    .any(|section| section.trim().is_empty())
                || required_sections
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    != required_sections.len()
                || !headings.eq(required_sections.iter().map(String::as_str))
            {
                return Err(error(
                    line_number + 1,
                    "H2 headings must match required_sections without duplicates",
                ));
            }
            ("docs", schema_version, id)
        }
    };
    if *version != 1 {
        return Err(error(2, "schema_version must be 1"));
    }
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(error(2, "invalid ID"));
    }
    let filename = if directory == "docs" {
        id.to_ascii_uppercase()
    } else {
        id.clone()
    };
    if file != format!("{directory}/{filename}.md") {
        return Err(error(2, "the path does not match the kind and ID"));
    }
    if body.trim().is_empty() {
        return Err(error(line_number + 1, "the Markdown body is empty"));
    }
    Ok(Blueprint { metadata, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_blueprints_match_the_schema() {
        let mut ids = std::collections::HashSet::new();
        for (file, source) in EMBEDDED {
            let blueprint = parse(file, source).unwrap();
            let id = match blueprint.metadata {
                Metadata::Rule { id, .. }
                | Metadata::Skill { id, .. }
                | Metadata::Agent { id, .. }
                | Metadata::Spec { id, .. } => id,
            };
            assert!(ids.insert(id));
        }
    }

    #[test]
    fn interview_skills_cannot_request_workflow_writes() {
        let source = include_str!("../blueprints/skills/hypercoop-grill-me.md");
        assert!(
            parse(
                "skills/hypercoop-grill-me.md",
                &source.replace("[specs]", "[workflow]")
            )
            .is_err()
        );
    }

    #[test]
    fn research_roles_share_identical_evidence_rules() {
        let block = |id: &str| {
            let (_, source) = EMBEDDED
                .iter()
                .find(|(file, _)| *file == format!("agents/{id}.md"))
                .unwrap();
            let start = source.find("<!-- BEGIN evidence-rules -->").unwrap();
            let end = source.find("<!-- END evidence-rules -->").unwrap();
            source[start..end].to_owned()
        };
        assert_eq!(block("researcher"), block("product-analyst"));
    }

    #[test]
    fn rejects_invalid_metadata_and_accepts_crlf() {
        let (file, source) = EMBEDDED[0];
        assert!(parse(file, &source.replace('\n', "\r\n")).is_ok());
        for invalid in [
            source.replace("activation: always", "activation: manual"),
            source.replace("schema_version: 1", "schema_version: 2"),
            source.replace("id: global", "id: other"),
            source.replace("id: global", "id: global\nextra: true"),
        ] {
            assert!(parse(file, &invalid).is_err());
        }
    }
}
