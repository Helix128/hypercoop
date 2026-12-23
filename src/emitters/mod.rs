mod agy;
mod claude;
mod codex;
mod opencode;

use std::collections::{BTreeMap, btree_map::Entry};

use hypercoop::{
    blueprints::{self, Blueprint, Metadata, SourceAccess, TestExecution},
    config::{self, Config, WorkflowMode},
};
use serde::Serialize;

pub(crate) const BEGIN_MARKER: &str = "<!-- BEGIN hypercoop -->";
pub(crate) const END_MARKER: &str = "<!-- END hypercoop -->";

#[derive(Clone, Copy)]
pub enum Target {
    Codex,
    Claude,
    Agy,
    Opencode,
    All,
}

impl Target {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "agy" => Some(Self::Agy),
            "opencode" => Some(Self::Opencode),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub content: String,
    pub protected: bool,
}

pub(crate) type Outputs = BTreeMap<String, Output>;

fn insert(outputs: &mut Outputs, path: String, output: Output) -> Result<(), String> {
    match outputs.entry(path) {
        Entry::Vacant(entry) => {
            entry.insert(output);
        }
        Entry::Occupied(entry) if entry.get() == &output => {}
        Entry::Occupied(entry) => return Err(format!("conflicting outputs for {}", entry.key())),
    }
    Ok(())
}

pub fn render(target: Target, config: &Config) -> Result<Outputs, String> {
    render_with_mode(target, WorkflowMode::Auto, config)
}

pub fn render_with_mode(
    target: Target,
    mode: WorkflowMode,
    config: &Config,
) -> Result<Outputs, String> {
    let mut outputs = Outputs::new();
    let blueprints = blueprints::EMBEDDED
        .iter()
        .map(|(path, source)| blueprints::parse(path, source).map_err(|err| err.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let rules = blueprints
        .iter()
        .filter(|bp| matches!(bp.metadata, Metadata::Rule { .. }))
        .map(|bp| bp.body.trim_end())
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n";
    let targets: &[_] = match target {
        Target::All => &[Target::Codex, Target::Claude, Target::Agy],
        _ => std::slice::from_ref(&target),
    };

    for bp in &blueprints {
        if let Metadata::Spec { id, .. } = &bp.metadata {
            insert(
                &mut outputs,
                format!("docs/{}.md", id.to_ascii_uppercase()),
                Output {
                    content: bp.body.into(),
                    protected: true,
                },
            )?;
        }
    }
    insert(
        &mut outputs,
        config::CONFIG_PATH.into(),
        Output {
            content: config::render_default(mode),
            protected: true,
        },
    )?;
    for &target in targets {
        let (root, rules_path, skill_path, rule_content) = if matches!(target, Target::Claude) {
            (
                "CLAUDE.md",
                ".claude/rules/workflow.md",
                ".claude/skills/hypercoop-discovery/SKILL.md",
                rules.clone(),
            )
        } else {
            (
                "AGENTS.md",
                ".agents/rules/workflow.md",
                ".agents/skills/hypercoop-discovery/SKILL.md",
                format!("---\ntrigger: always_on\n---\n{rules}"),
            )
        };
        insert(
            &mut outputs,
            root.into(),
            Output {
                content: progressive_disclosure_block(rules_path, skill_path, false),
                protected: false,
            },
        )?;
        insert(
            &mut outputs,
            rules_path.into(),
            Output {
                content: rule_content,
                protected: false,
            },
        )?;
        for bp in &blueprints {
            let output = match &bp.metadata {
                Metadata::Skill {
                    id, description, ..
                } => {
                    let dir = if matches!(target, Target::Claude) {
                        ".claude"
                    } else {
                        ".agents"
                    };
                    (
                        format!("{dir}/skills/{id}/SKILL.md"),
                        markdown(
                            &Identity {
                                name: id,
                                description,
                            },
                            bp.body,
                        )?,
                    )
                }
                Metadata::Agent { .. } => match target {
                    Target::Codex => codex::agent(bp, config)?,
                    Target::Claude => claude::agent(bp, config)?,
                    Target::Agy => agy::agent(bp)?,
                    Target::Opencode => opencode::agent(bp, config)?,
                    Target::All => unreachable!(),
                },
                _ => continue,
            };
            insert(
                &mut outputs,
                output.0,
                Output {
                    content: output.1,
                    protected: false,
                },
            )?;
        }
    }
    Ok(outputs)
}

/// Rules, skills and agent profiles for the user's home directory (no contracts, no project config).
/// Antigravity is skipped: it has no known user-level path for them.
pub fn render_global(target: Target) -> Result<Outputs, String> {
    let targets: &[_] = match target {
        Target::All => &[Target::Codex, Target::Claude],
        Target::Agy => {
            return Err("agy has no global rules path; use `hypercoop setup --global --target agy` for the MCP server".into());
        }
        _ => std::slice::from_ref(&target),
    };
    let mut outputs = Outputs::new();
    for &target in targets {
        let (managed, global_managed, rules, skill) = if matches!(target, Target::Claude) {
            (
                "CLAUDE.md",
                ".claude/CLAUDE.md",
                ".claude/rules/workflow.md",
                ".claude/skills/hypercoop-discovery/SKILL.md",
            )
        } else {
            (
                "AGENTS.md",
                ".codex/AGENTS.md",
                ".agents/rules/workflow.md",
                ".agents/skills/hypercoop-discovery/SKILL.md",
            )
        };
        let opencode = matches!(target, Target::Opencode);
        for (path, mut output) in render(target, &Config::default())? {
            if path.starts_with("docs/") || path == config::CONFIG_PATH {
                continue;
            }
            if opencode && path == managed {
                continue;
            }
            let path = if let Some(agent) = path.strip_prefix(".opencode/agents/") {
                format!(".config/opencode/agents/{agent}")
            } else if path == managed {
                output.content = progressive_disclosure_block(rules, skill, true);
                global_managed.to_owned()
            } else {
                // Said by the block of earlier versions, which Claude Code may no longer get.
                if path == ".claude/rules/workflow.md" {
                    output.content.push_str(CLAUDE_PATHS);
                }
                path
            };
            insert(&mut outputs, path, output)?;
        }
    }
    Ok(outputs)
}

const CLAUDE_PATHS: &str = "\nHypercoop is installed for every project. Contracts, written per project by the hypercoop-discovery skill (`~/.claude/skills/hypercoop-discovery/SKILL.md`): `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/TASKS.md`.\n";

fn progressive_disclosure_block(rules_path: &str, skill_path: &str, global: bool) -> String {
    let (intro, contracts) = if global {
        (
            "Hypercoop is installed for every project: contract-driven workflow, adaptive DAG dispatch, and isolated QA.",
            "Contracts, written per project by the hypercoop-discovery skill",
        )
    } else {
        (
            "This repository uses Hypercoop for contract-driven workflow, adaptive DAG dispatch, and isolated QA.",
            "Project contracts",
        )
    };
    let home = if global { "~/" } else { "" };
    format!(
        "{BEGIN_MARKER}\n\
         # Hypercoop\n\n\
         {intro}\n\n\
         Before acting on any request, ask the user about every ambiguity they would notice in the result, with the question tool when available, and keep asking until everything is clear. Read the code first and never ask what it answers. A subagent returns its questions to the lead instead. Details are in Clarify First in the rules below.\n\n\
         Main conversation only: before editing, deleting, installing, sending or publishing, restate the request and wait for an OK, except for a small change as defined under Small Changes in the rules; one OK covers the whole request, and questions and research run directly. The user can turn this off in `.hypercoop/local/me.md`.\n\n\
         - Rules & workflow: `{home}{rules_path}`\n\
         - Discovery skill: `{home}{skill_path}`\n\
         - {contracts}: `docs/PRD.md`, `docs/ARCHITECTURE.md`, `docs/TASKS.md`\n\
         {END_MARKER}\n"
    )
}

#[derive(Serialize)]
struct Identity<'a> {
    name: &'a str,
    description: &'a str,
}

fn markdown(header: &impl Serialize, body: &str) -> Result<String, String> {
    let yaml = serde_saphyr::to_string(header).map_err(|err| err.to_string())?;
    Ok(format!("---\n{}\n---\n{body}", yaml.trim_end()))
}

fn tool_access<'a>(bp: &'a Blueprint<'_>) -> (&'a str, &'a str, bool, bool) {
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
    (
        id,
        description,
        matches!(source_access, SourceAccess::ReadWrite),
        matches!(test_execution, TestExecution::Workspace),
    )
}

fn web_access(bp: &Blueprint<'_>) -> bool {
    matches!(
        bp.metadata,
        Metadata::Agent {
            web_access: true,
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_outputs_require_identical_content() {
        let mut outputs = Outputs::new();
        for content in ["identical", "identical"] {
            insert(
                &mut outputs,
                "AGENTS.md".into(),
                Output {
                    content: content.into(),
                    protected: false,
                },
            )
            .unwrap();
        }
        assert_eq!(outputs.len(), 1);
        assert!(
            insert(
                &mut outputs,
                "AGENTS.md".into(),
                Output {
                    content: "divergent".into(),
                    protected: false
                }
            )
            .is_err()
        );
    }

    #[test]
    fn codex_agents_emit_expected_sandbox_mode() {
        let outputs = render(Target::Codex, &Config::default()).unwrap();

        let cases = [
            (".codex/agents/architect.toml", "architect", "read-only"),
            (".codex/agents/worker.toml", "worker", "workspace-write"),
            (
                ".codex/agents/qa-auditor.toml",
                "qa-auditor",
                "workspace-write",
            ),
        ];

        for (path, expected_name, expected_sandbox) in cases {
            let output = outputs.get(path).expect("missing codex agent output");
            assert!(!output.protected);
            let parsed: toml::Value = toml::from_str(&output.content).unwrap();
            assert_eq!(parsed["name"].as_str(), Some(expected_name));
            assert_eq!(parsed["sandbox_mode"].as_str(), Some(expected_sandbox));
            assert!(parsed["description"].as_str().is_some());
            assert!(parsed.get("model").is_none());
            assert!(parsed.get("model_reasoning_effort").is_none());
            assert!(parsed["developer_instructions"].as_str().is_some());
        }
    }

    #[test]
    fn web_tools_appear_only_in_claude_profiles_of_web_roles() {
        let outputs = render(Target::All, &Config::default()).unwrap();
        for id in ["researcher", "product-analyst"] {
            let claude = &outputs[&format!(".claude/agents/{id}.md")].content;
            assert!(claude.contains("tools: Read, Grep, Glob, Edit, Write, WebSearch, WebFetch"));
            let codex = &outputs[&format!(".codex/agents/{id}.toml")].content;
            let agy = &outputs[&format!(".agents/agents/{id}/agent.md")].content;
            let codex: toml::Value = toml::from_str(codex).unwrap();
            assert_eq!(codex["sandbox_mode"].as_str(), Some("workspace-write"));
            assert!(agy.contains("tools:\n- read_file\n- edit_file\n- write_file\n"));
            assert!(
                agy.contains("commandExecutionPolicy: \"off\"")
                    || agy.contains("commandExecutionPolicy: off")
            );
        }
        for (path, output) in &outputs {
            let is_web_role = path.contains("researcher") || path.contains("product-analyst");
            let header = output.content.split("\n---\n").next().unwrap();
            let has_web = path.starts_with(".claude/agents/") && header.contains("WebSearch");
            assert_eq!(
                has_web,
                path.starts_with(".claude/agents/") && is_web_role,
                "{path}"
            );
            if !path.starts_with(".claude/") {
                assert!(
                    !header.contains("WebSearch") && !header.contains("WebFetch"),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn config_toml_is_emitted_as_protected_for_auto_and_strict() {
        for mode in [WorkflowMode::Auto, WorkflowMode::Strict] {
            let outputs = render_with_mode(Target::All, mode, &Config::default()).unwrap();
            let output = outputs
                .get(config::CONFIG_PATH)
                .expect("missing config.toml output");
            assert!(output.protected);
            assert_eq!(output.content, config::render_default(mode));
            let parsed: config::Config = toml::from_str(&output.content).unwrap();
            assert_eq!(parsed.mode, mode);
        }

        let default_outputs = render(Target::Codex, &Config::default()).unwrap();
        let default_config = default_outputs
            .get(config::CONFIG_PATH)
            .expect("missing default config.toml output");
        assert!(default_config.protected);
        assert_eq!(
            default_config.content,
            config::render_default(WorkflowMode::Auto)
        );
    }

    #[test]
    fn architect_prompt_and_outputs_do_not_require_terminal_commands() {
        #[derive(serde::Deserialize)]
        struct ClaudeHeader {
            tools: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct AgyHeader {
            tools: Vec<String>,
            command_execution_policy: String,
        }

        let outputs = render(Target::All, &Config::default()).unwrap();

        let codex = &outputs[".codex/agents/architect.toml"].content;
        let codex_lower = codex.to_ascii_lowercase();
        assert!(!codex_lower.contains("terminal"));
        assert!(!codex_lower.contains("run_command"));

        let claude = &outputs[".claude/agents/architect.md"].content;
        let claude_frontmatter = claude
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap()
            .0;
        let claude_header: ClaudeHeader = serde_saphyr::from_str(claude_frontmatter).unwrap();
        assert_eq!(claude_header.tools, "Read, Grep, Glob");
        assert!(!claude.contains("Bash"));
        assert!(!claude.to_ascii_lowercase().contains("terminal"));

        let agy = &outputs[".agents/agents/architect/agent.md"].content;
        let agy_frontmatter = agy
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap()
            .0;
        let agy_header: AgyHeader = serde_saphyr::from_str(agy_frontmatter).unwrap();
        assert_eq!(agy_header.tools, vec!["read_file"]);
        assert_eq!(agy_header.command_execution_policy, "off");
        assert!(!agy.contains("run_command"));
        assert!(!agy.to_ascii_lowercase().contains("terminal"));
    }

    #[test]
    fn progressive_disclosure_and_rules_deduplicate_cleanly() {
        let all = render(Target::All, &Config::default()).unwrap();
        let codex = render(Target::Codex, &Config::default()).unwrap();
        let agy = render(Target::Agy, &Config::default()).unwrap();
        let claude = render(Target::Claude, &Config::default()).unwrap();

        assert_eq!(codex["AGENTS.md"], agy["AGENTS.md"]);
        assert_eq!(codex["AGENTS.md"], all["AGENTS.md"]);
        assert_eq!(
            codex[".agents/rules/workflow.md"],
            agy[".agents/rules/workflow.md"]
        );
        assert_eq!(
            codex[".agents/rules/workflow.md"],
            all[".agents/rules/workflow.md"]
        );
        assert_eq!(claude["CLAUDE.md"], all["CLAUDE.md"]);
        assert_eq!(
            claude[".claude/rules/workflow.md"],
            all[".claude/rules/workflow.md"]
        );

        let agents_md = &all["AGENTS.md"].content;
        assert!(agents_md.starts_with(&format!("{BEGIN_MARKER}\n")));
        assert!(agents_md.ends_with(&format!("{END_MARKER}\n")));
        for expected in [
            "docs/PRD.md",
            "docs/ARCHITECTURE.md",
            "docs/TASKS.md",
            ".agents/skills/hypercoop-discovery/SKILL.md",
            ".agents/rules/workflow.md",
        ] {
            assert!(agents_md.contains(expected), "{agents_md}");
        }
        assert!(!agents_md.contains("Global Rules"));
        for global in [false, true] {
            let block = progressive_disclosure_block("rules", "skill", global);
            assert!(block.contains(
                "Before acting on any request, ask the user about every ambiguity they would notice"
            ));
            assert!(block.contains("keep asking until everything is clear"));
            assert!(block.contains("A subagent returns its questions to the lead"));
            for part in [
                "Main conversation only",
                "restate the request and wait for an OK",
                "except for a small change as defined under Small Changes in the rules",
                "one OK covers the whole request",
                "questions and research run directly",
                "turn this off in `.hypercoop/local/me.md`",
            ] {
                assert!(block.contains(part), "{block}");
            }
        }

        let claude_md = &all["CLAUDE.md"].content;
        assert!(claude_md.starts_with(&format!("{BEGIN_MARKER}\n")));
        assert!(claude_md.ends_with(&format!("{END_MARKER}\n")));
        for expected in [
            "docs/PRD.md",
            "docs/ARCHITECTURE.md",
            "docs/TASKS.md",
            ".claude/skills/hypercoop-discovery/SKILL.md",
            ".claude/rules/workflow.md",
        ] {
            assert!(claude_md.contains(expected), "{claude_md}");
        }

        let agents_rules = &all[".agents/rules/workflow.md"].content;
        assert!(agents_rules.starts_with("---\ntrigger: always_on\n---\n# Global Rules"));
        assert!(agents_rules.contains("# Workflow"));
        assert!(agents_rules.contains("dispatch_plan"));

        let claude_rules = &all[".claude/rules/workflow.md"].content;
        assert!(claude_rules.starts_with("# Global Rules"));
        assert!(claude_rules.contains("# Workflow"));
    }

    fn opencode_permissions(outputs: &Outputs, id: &str) -> Vec<[String; 3]> {
        #[derive(serde::Deserialize)]
        struct Header {
            description: String,
            mode: String,
            permissions: Vec<BTreeMap<String, String>>,
        }
        let content = &outputs[&format!(".opencode/agents/{id}.md")].content;
        let frontmatter = content
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap()
            .0;
        let header: Header = serde_saphyr::from_str(frontmatter).unwrap();
        assert!(!header.description.is_empty());
        assert_eq!(header.mode, "subagent");
        header
            .permissions
            .iter()
            .map(|rule| ["action", "resource", "effect"].map(|key| rule[key].clone()))
            .collect()
    }

    #[test]
    fn opencode_profiles_carry_role_permissions_and_no_other_client_paths() {
        let outputs = render(Target::Opencode, &Config::default()).unwrap();
        for path in outputs.keys() {
            assert!(
                !path.starts_with(".codex/")
                    && !path.starts_with(".claude/")
                    && path != "CLAUDE.md",
                "{path}"
            );
        }
        for path in [
            "AGENTS.md",
            ".agents/rules/workflow.md",
            ".agents/skills/hypercoop-discovery/SKILL.md",
        ] {
            assert!(outputs.contains_key(path), "{path}");
        }
        let rules = |rules: &[[&str; 3]]| {
            rules
                .iter()
                .map(|rule| rule.map(str::to_owned))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            opencode_permissions(&outputs, "worker"),
            rules(&[
                ["subagent", "*", "deny"],
                ["webfetch", "*", "deny"],
                ["websearch", "*", "deny"],
            ])
        );
        assert_eq!(
            opencode_permissions(&outputs, "qa-auditor"),
            rules(&[
                ["subagent", "*", "deny"],
                ["edit", "*", "deny"],
                ["webfetch", "*", "deny"],
                ["websearch", "*", "deny"],
            ])
        );
        assert_eq!(
            opencode_permissions(&outputs, "researcher"),
            rules(&[
                ["subagent", "*", "deny"],
                ["edit", "*", "deny"],
                ["edit", ".hypercoop/artifacts/*", "allow"],
                ["edit", "*/.hypercoop/artifacts/*", "allow"],
                ["shell", "*", "deny"],
            ])
        );
        assert_eq!(
            opencode_permissions(&outputs, "architect"),
            rules(&[
                ["subagent", "*", "deny"],
                ["edit", "*", "deny"],
                ["shell", "*", "deny"],
                ["webfetch", "*", "deny"],
                ["websearch", "*", "deny"],
            ])
        );
    }

    #[test]
    fn opencode_model_combines_model_and_effort_only_when_model_is_set() {
        let cases = [
            (
                "model = \"openai/gpt-5\"\neffort = \"high\"\n",
                Some("model: openai/gpt-5#high"),
            ),
            ("model = \"openai/gpt-5\"\n", Some("model: openai/gpt-5\n")),
            ("effort = \"high\"\n", None),
        ];
        for (setting, expected) in cases {
            let config: Config = toml::from_str(&format!(
                "{}[roles.worker.opencode]\n{setting}",
                config::render_default(WorkflowMode::Auto)
            ))
            .unwrap();
            let outputs = render(Target::Opencode, &config).unwrap();
            let content = &outputs[".opencode/agents/worker.md"].content;
            let header = content.split("\n---\n").next().unwrap();
            match expected {
                Some(line) => assert!(header.contains(line), "{header}"),
                None => assert!(!header.contains("model:"), "{header}"),
            }
        }
    }

    #[test]
    fn opencode_shares_identical_root_outputs_with_codex_and_stays_opt_in() {
        let codex = render(Target::Codex, &Config::default()).unwrap();
        let opencode = render(Target::Opencode, &Config::default()).unwrap();
        for path in [
            "AGENTS.md",
            ".agents/rules/workflow.md",
            ".agents/skills/hypercoop-discovery/SKILL.md",
        ] {
            assert_eq!(codex[path], opencode[path], "{path}");
        }
        assert_eq!(
            render(Target::Opencode, &Config::default()).unwrap(),
            opencode
        );
        let all = render(Target::All, &Config::default()).unwrap();
        assert!(all.keys().all(|path| !path.starts_with(".opencode/")));
    }

    #[test]
    fn opencode_global_render_maps_agents_and_drops_root_agents_md() {
        let global = render_global(Target::Opencode).unwrap();
        assert!(global.contains_key(".config/opencode/agents/worker.md"));
        assert!(global.contains_key(".agents/rules/workflow.md"));
        assert!(global.contains_key(".agents/skills/hypercoop-discovery/SKILL.md"));
        for path in global.keys() {
            assert!(
                !path.starts_with(".opencode/") && !path.ends_with("AGENTS.md"),
                "{path}"
            );
        }
        let all = render_global(Target::All).unwrap();
        assert!(all.keys().all(|path| !path.contains("opencode")));
    }
}
